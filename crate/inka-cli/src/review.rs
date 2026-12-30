//! The `inka review` command: the queue of targets needing a decision, an
//! interactive loop over it, and a non-interactive single-target form.
//!
//! The command reads and records through the pair of functions `inka serve`
//! goes through too: the core's [`page`](core_review::page) generates what is
//! shown — the queue, derived by the same validity function `inka eval`
//! reads, and where every node stands — and the core's
//! [`decide`](core_review::decide) records a decision. The single-target
//! form reads no page, so it first asks the core's
//! [`check_store`](core_review::check_store) whether the records read. This
//! module only loads the project, prompts, and renders: it computes no page
//! and writes no record of its own. Writing is append-only by construction: no code path
//! here rewrites or deletes an existing line. Timestamps are taken in this
//! layer and passed in.
//!
//! Every decision binds to the hash that was on screen and is recorded only
//! if the project still reads as it did when that target was shown, so an
//! edit made elsewhere while a session runs cannot be accepted unseen. An
//! interactive session does not hold one reading of the project for its
//! whole life: each decision is conditional on a reading taken for it. When
//! the project has changed under a target that is on screen, nothing is
//! recorded, the project is read again, and the target is shown as it reads
//! now. What stopped one decision — a record another reviewer wrote, a write
//! that failed — does not stop the next.
//!
//! Standard output is styled through the `console` crate. A hue means one of
//! three things: the review state (not accepted, stale, accepted by others,
//! declined, blocked), the
//! status `inka eval` gives a child (established, blamed, not established)
//! or, in blue, a block id. The state is always spelled out too, so the
//! uncoloured rendering loses nothing. Styling wraps text that has already
//! been through [`Screen::shown`]; it is never read from a source file or a
//! record. Descriptions are wrapped to the terminal by `textwrap`, and the
//! guides that hang the entries under their list are drawn by `termtree`.
//!
//! A target is the local view its acceptance binds to, and one thing more: the
//! frame of each direct child says where that child stands — its status, and
//! when it is blamed, why. The queue offers a parent whatever state its
//! children are in, and a child that is blocked never comes up in the walk at
//! all; without this a reviewer could not tell why a parent turned up before
//! the claims under it. The status is not part of the local view and no
//! acceptance binds to it.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use console::{Alignment, Style, measure_text_width, pad_str};
use inka_core::argument::{Argument, load_argument_with};
use inka_core::counting::Reviewing;
use inka_core::eval::{BlameReason, LeftOutRecord};
use inka_core::graph::Side;
use inka_core::identity::{Device, Issuers};
use inka_core::judge::{self, Judge};
use inka_core::local::{ChildrenContent, ItemContent, LocalContent};
use inka_core::normalize;
use inka_core::queue::QueueChoice;
#[cfg(test)]
use inka_core::queue::QueueOrder;
use inka_core::record::Timestamp;
use inka_core::record::node::Frontend;
use inka_core::records::StoreError;

use inka_core::records;
use inka_core::review::{
    self as core_review, BlockedReason, DecideError, PageData, QueueItem, QueueState, ReviewQueue,
    Reviewer,
};
use inka_core::source::{Diagnostics, Error, SourceMap};
use inka_core::stand_in::{self, Run};
use inka_core::storage::WorkingTree;
use inka_core::view::{ArgumentView, Mode, Property, ViewNode};
use inka_core::wire::{FailingHold, NodeData, Status};
use termtree::{GlyphPalette, Tree};

use crate::auth;
use crate::check::Outcome;
use crate::load::load_project_view_with;
use crate::render::render;

mod policy;
mod sign;
mod single;
mod walk;

pub use policy::PolicyForm;
pub use single::Decision;
pub use walk::{Uncovered, uncovered, unregistered};

/// What one `inka review` invocation was asked to do.
#[derive(Debug)]
pub struct Request {
    /// Who is reviewing; records append to `records/<approver>.jsonl`.
    pub approver: String,
    /// The key and the certificate on this device that every record is
    /// signed with, whose reviewer is `approver`; `None` writes unsigned
    /// records.
    pub device: Option<Device>,
    /// How the list and the walk are narrowed and ordered: by review state,
    /// tag and namespace, and in which order (`queue::QueueChoice`). The
    /// counts are not narrowed.
    pub choice: QueueChoice,
    /// List each record the filters of the policy leave out, in the list
    /// and at the start and end of the walk, instead of only how many:
    /// `--verbose`.
    pub verbose: bool,
    /// The selected form of the command.
    pub action: Action,
}

impl Request {
    /// Who the session is: the certificate's reviewer when it signs, the
    /// name it was given otherwise.
    fn reviewing(&self) -> Reviewing<'_> {
        match &self.device {
            Some(device) => Reviewing::signed(device.signer()),
            None => Reviewing::unsigned(&self.approver),
        }
    }
}

/// The forms of the command.
#[derive(Debug)]
pub enum Action {
    /// Show the queue and exit.
    List,
    /// Record one decision, given whole on the command line.
    Single {
        /// The decision to record, with what it is on.
        decision: Decision,
    },
    /// Walk the queue one target at a time.
    Interactive {
        /// Walk every target, those the reviewer has judged among them:
        /// `--all`.
        all: bool,
    },
    /// Offer each unsigned hold to be signed again, one at a time:
    /// `--sign-holds`.
    SignHolds,
    /// Review the parts of the policy instead of the nodes: `--policy`.
    Policy {
        /// The version the policy in the file replaces, as `--replaces`
        /// states it; `None` leaves it to what the store puts forward.
        replaces: Option<String>,
        /// The form of the review.
        form: PolicyForm,
        /// `--online`: GitHub is asked for the name of each account a
        /// member of a role shown is written as.
        online: bool,
    },
}

/// The command's connection to the terminal, injected so tests can drive the
/// interactive loop with a scripted reader and a fixed clock.
pub struct Session<'a> {
    /// Where interactive answers are read from.
    pub input: &'a mut dyn BufRead,
    /// Whether that input is a terminal; the interactive form refuses a pipe.
    pub input_is_tty: bool,
    /// The clock, read once per recorded decision.
    pub now: &'a mut dyn FnMut() -> Timestamp,
    /// How standard output is presented.
    pub screen: Screen,
}

/// How the command's standard output is presented, injected so tests render
/// deterministically whatever terminal they run in.
#[derive(Debug, Clone, Copy)]
pub struct Screen {
    /// Whether output carries ANSI styling.
    pub color: bool,
    /// The terminal width in columns, which the rule of a target's header
    /// fills.
    pub width: usize,
}

impl Screen {
    /// The width assumed when standard output is not a terminal.
    pub const DEFAULT_WIDTH: usize = 80;

    /// `style`, switched on or off by this screen alone: the crate's own
    /// terminal detection never decides.
    fn styled(self, style: Style) -> Style {
        style.force_styling(self.color)
    }

    /// Text out of a source file or a record, as one line of the terminal
    /// shows it.
    ///
    /// A control character must not reach the terminal, where an escape
    /// sequence could spoof the prompt the reviewer answers, and a
    /// bidirectional embedding, override or isolate control must not either,
    /// so text cannot be shown in an order other than the one that was
    /// hashed. The hashes keep these characters, so none is dropped: each is
    /// drawn as its stand-in, its code point as in `<U+202E>`
    /// ([`inka_core::stand_in`], which lists them), in reverse video when
    /// the output is styled. Reverse video is switched on and off by itself,
    /// so the style around the text carries on after it. Tabs are ordinary
    /// content, as are the other format characters, such as the joiners
    /// emoji are built from.
    ///
    /// The text is one line: what has several is split first
    /// ([`lines`]). A line feed left in it would break the line where the
    /// layout has none, so it is drawn as a stand-in too.
    pub(crate) fn shown(self, text: &str) -> String {
        let mut shown = String::with_capacity(text.len());
        for run in stand_in::runs(text) {
            match run {
                Run::Text(text) => {
                    for (index, line) in text.split('\n').enumerate() {
                        if index > 0 {
                            self.stand_in('\n', &mut shown);
                        }
                        shown.push_str(line);
                    }
                }
                Run::StandIn(character) => self.stand_in(character, &mut shown),
            }
        }
        shown
    }

    /// Writes the stand-in of `character` to `shown`.
    fn stand_in(self, character: char, shown: &mut String) {
        let stand_in = stand_in::stand_in(character);
        if self.color {
            // SGR 7 and 27: reverse video on and off, and nothing else.
            let _ = write!(shown, "\u{1b}[7m{stand_in}\u{1b}[27m");
        } else {
            shown.push_str(&stand_in);
        }
    }

    /// A screen without styling: what is written to standard error, and
    /// into a message whose caller decides where it goes.
    const UNSTYLED: Screen = Screen {
        color: false,
        width: Screen::DEFAULT_WIDTH,
    };

    /// A block id, wherever one is shown.
    fn id(self) -> Style {
        self.styled(Style::new().blue().bold())
    }

    /// Emphasis that names nothing: the keys of the prompt.
    fn bold(self) -> Style {
        self.styled(Style::new().bold())
    }

    fn dim(self) -> Style {
        self.styled(Style::new().dim())
    }

    fn key(self) -> Style {
        self.styled(Style::new().cyan())
    }

    /// The hue of a review state.
    fn group(self, group: Group) -> Style {
        self.styled(match group {
            Group::NotAccepted => Style::new().yellow(),
            Group::ChangedSinceAccepted => Style::new().magenta(),
            Group::AcceptedByOthers => Style::new().green(),
            Group::OnHold => Style::new().red(),
            Group::Blocked => Style::new().dim(),
        })
    }

    /// The hue of a child's status, the same the web UI gives it.
    fn status(self, status: &Status) -> Style {
        self.styled(match status {
            Status::Established | Status::DefeaterResolved => Style::new().green(),
            Status::Blamed { .. } | Status::DefeaterStanding { .. } => Style::new().red(),
            Status::Unestablished => Style::new().dim(),
        })
    }

    /// The hue of a side: the pro side that of what is established, the con
    /// side that of what stands against it.
    fn side(self, side: Side) -> Style {
        self.styled(match side {
            Side::Pro => Style::new().green(),
            Side::Con => Style::new().red(),
        })
    }

    /// A target as `mode:id`, the mode receding behind the id.
    fn target(self, mode: Mode, id: &str) -> String {
        format!(
            "{}{}",
            self.dim().apply_to(format!("{}:", mode.name())),
            self.id().apply_to(id)
        )
    }
}

/// The review states the output groups and colours by.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    NotAccepted,
    ChangedSinceAccepted,
    AcceptedByOthers,
    OnHold,
    Blocked,
}

impl Group {
    const fn of(state: &QueueState) -> Self {
        match state {
            QueueState::NotAccepted => Group::NotAccepted,
            QueueState::ChangedSinceAccepted { .. } => Group::ChangedSinceAccepted,
            QueueState::AcceptedByOthers { .. } => Group::AcceptedByOthers,
            QueueState::OnHold { .. } => Group::OnHold,
        }
    }

    /// The state as a target's header spells it: an acceptance of an earlier
    /// text is changed since accepted, as `web-ui.md` names it.
    const fn name(self) -> &'static str {
        match self {
            Group::NotAccepted => "not accepted",
            Group::ChangedSinceAccepted => "changed since accepted",
            Group::AcceptedByOthers => "accepted by others",
            Group::OnHold => "on hold",
            Group::Blocked => "blocked",
        }
    }

    /// The state as a section heading spells it.
    const fn heading(self) -> &'static str {
        match self {
            Group::NotAccepted => "Not accepted",
            Group::ChangedSinceAccepted => "Changed since accepted",
            Group::AcceptedByOthers => "Accepted by others",
            Group::OnHold => "On hold",
            Group::Blocked => "Blocked",
        }
    }
}

/// Runs `inka review` against `project_dir`, writing the queue or recorded
/// decisions to `out` and any findings to `err`.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out` or `err`.
pub fn run(
    project_dir: &Path,
    request: &Request,
    mut session: Session<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    let screen = session.screen;
    if let Action::Policy {
        replaces,
        form,
        online,
    } = &request.action
    {
        // GitHub is asked only with `--online`, and, in a build that trusts
        // the test issuer, only where its variable says.
        let api = auth::github_api_of_this_build();
        let ask =
            |number: &str| auth::github_name_of(api.as_deref().map_err(Clone::clone)?, number);
        let asked = policy::Asked {
            project_dir,
            request,
            replaces: replaces.as_deref(),
            ask: if *online { Some(&ask) } else { None },
        };
        return policy::run(&asked, form, &mut session, out, err, color);
    }
    // Everything is read through the storage the records are written
    // through, so a decision is recorded only on the project as it was read.
    let storage = WorkingTree::new(project_dir);
    let Some(argument) = load_project_view_with(project_dir, &storage, err, color)? else {
        return Ok(Outcome::Failed);
    };
    let records_dir = records::store_dir(project_dir);
    let context = Reviewer {
        storage: &storage,
        records_dir: &records_dir,
        approver: &request.approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        // A decision given on the command line is one no page was shown for.
        frontend: match request.action {
            Action::Single { .. } => Frontend::ReviewArgs,
            Action::List
            | Action::Interactive { .. }
            | Action::SignHolds
            | Action::Policy { .. } => Frontend::Review,
        },
        issuers: Issuers::shipped(),
        device: request.device.as_ref(),
    };

    if let Action::Single { decision } = &request.action {
        return match single::run(project_dir, &context, &argument, decision, &mut session) {
            Ok(lines) => {
                for line in lines {
                    writeln!(out, "{line}")?;
                }
                Ok(Outcome::Ok)
            }
            Err(message) => fail(&message, err, color),
        };
    }

    if let Action::Interactive { all } = request.action {
        drop(storage);
        return walk::run(project_dir, request, all, &mut session, out, err, color);
    }

    if let Action::SignHolds = request.action {
        drop(storage);
        return sign::run(project_dir, request, &mut session, out, err, color);
    }

    // The page is this reviewer's: what only others accepted is theirs to
    // judge too.
    let page = match core_review::page_for(
        &argument,
        &records_dir,
        &storage,
        Some(context.reviewing()),
        context.issuers,
    ) {
        Ok(page) => page,
        Err(error) => return fail(&error.to_string(), err, color),
    };
    write_queue(
        &page,
        &argument.view,
        (&request.choice, request.verbose),
        screen,
        out,
    )?;
    Ok(Outcome::Ok)
}

/// One reading of the project: the argument, and the reviewer's page of it,
/// read through one storage. It is what one decision is shown from and what
/// the write of that decision is conditional on.
///
/// A storage is one reading: it remembers what it read first, and a write
/// through it is refused once the project is no longer that. A session that
/// kept one for its whole life would be stopped for good by the first
/// record anyone else wrote, or by its own write failing part way. So the
/// session takes a new reading after every write it attempts, and whenever
/// it is told that the project has changed.
struct Reading {
    storage: WorkingTree,
    /// The record directory of the project.
    store: PathBuf,
    argument: Argument,
    page: PageData,
}

impl Reading {
    /// Reads the project at `project_dir` and the page of `reviewer`.
    fn take(project_dir: &Path, reviewer: Reviewing<'_>) -> Result<Self, String> {
        let storage = WorkingTree::new(project_dir);
        let argument = load_argument_with(project_dir, &storage)
            .map_err(|_| "the project no longer checks; run `inka check` to see why".to_owned())?;
        let store = records::store_dir(project_dir);
        let page = core_review::page_for(
            &argument,
            &store,
            &storage,
            Some(reviewer),
            Issuers::shipped(),
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            storage,
            store,
            argument,
            page,
        })
    }

    /// The target named `id` as this reading has it — its place in the
    /// queue and its node — or `None` when it takes no decision in it.
    fn target(&self, id: &str) -> Option<(&QueueItem, &ViewNode)> {
        let item = self
            .page
            .queue
            .items
            .iter()
            .find(|item| item.id == id && item.state.takes_decision())?;
        Some((item, self.argument.view.node(id)?))
    }

    /// The reviewer of `request`, recording through this reading.
    fn reviewer<'a>(&'a self, request: &'a Request) -> Reviewer<'a> {
        Reviewer {
            storage: &self.storage,
            records_dir: &self.store,
            approver: &request.approver,
            phase: &self.argument.manifest.phases.current,
            policy_canonical: self.argument.policy_canonical.as_ref(),
            frontend: Frontend::Review,
            issuers: Issuers::shipped(),
            device: request.device.as_ref(),
        }
    }
}

/// Whether a decision was not recorded because the project is no longer
/// what was read for it: the answer a new reading follows.
fn has_changed(error: &DecideError) -> bool {
    matches!(
        error,
        DecideError::Changed { .. }
            | DecideError::SideChanged { .. }
            | DecideError::Store(StoreError::Changed { .. })
    )
}

/// Where every node stands, by id: what a child's frame reads its status
/// from. A node missing from it is drawn without one.
type Statuses<'a> = HashMap<&'a str, &'a NodeData>;

fn statuses_of(nodes: &[NodeData]) -> Statuses<'_> {
    nodes.iter().map(|node| (node.id.as_str(), node)).collect()
}

/// What is said of a target that no longer takes a decision.
fn settled_line(mode: Mode, id: &str, screen: Screen) -> String {
    format!("{} needs no decision any more", screen.target(mode, id))
}

/// What is said of a target that a narrowed walk was to come to and that
/// the filters no longer admit as the project reads now: one that lost a
/// tag, or was moved to another namespace.
fn untagged_line(mode: Mode, id: &str, choice: &QueueChoice, screen: Screen) -> String {
    if choice.namespaces.is_empty() && choice.states.is_empty() {
        return format!(
            "{} no longer carries {}: left out of this walk",
            screen.target(mode, id),
            named_tags(&choice.tags)
        );
    }
    format!(
        "{} is no longer listed: left out of this walk",
        screen.target(mode, id)
    )
}

/// Tags as a report names them: `#mass #power`.
fn named_tags(tags: &[String]) -> String {
    let named: Vec<String> = tags.iter().map(|tag| format!("#{tag}")).collect();
    named.join(" ")
}

/// What a choice shows, in words, for the line a report says while a filter
/// is active: `what carries #mass`, `what is on-hold or blocked and is in
/// power or ::`.
fn shown_only(choice: &QueueChoice) -> String {
    let mut parts = Vec::new();
    if !choice.tags.is_empty() {
        parts.push(format!("carries {}", named_tags(&choice.tags)));
    }
    if !choice.states.is_empty() {
        let states: Vec<&str> = choice.states.iter().map(|state| state.name()).collect();
        parts.push(format!("is {}", states.join(" or ")));
    }
    if !choice.namespaces.is_empty() {
        let namespaces: Vec<&str> = choice
            .namespaces
            .iter()
            .map(|namespace| {
                if namespace.is_empty() {
                    "::"
                } else {
                    namespace
                }
            })
            .collect();
        parts.push(format!("is in {}", namespaces.join(" or ")));
    }
    format!("what {}", parts.join(" and "))
}

/// The sentence a report says while a filter is active: what it shows, and
/// that `whole` is not narrowed by it.
fn filter_line(choice: &QueueChoice, shown: &str, whole: &str) -> String {
    format!(
        "showing only {}: {shown}; {whole} of the whole argument",
        shown_only(choice)
    )
}

/// A new reading of the project for the session, or `None`, with the reason
/// said, when the project can no longer be read as one to review.
fn read_again(
    project_dir: &Path,
    request: &Request,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Option<Reading>> {
    match Reading::take(project_dir, request.reviewing()) {
        Ok(reading) => Ok(Some(reading)),
        Err(message) => {
            fail(&message, err, color)?;
            err.flush()?;
            Ok(None)
        }
    }
}

/// Reads one input line, tolerating invalid UTF-8: a stray byte becomes the
/// replacement character instead of aborting the session mid-queue. `None`
/// means end of input.
fn read_answer(session: &mut Session<'_>) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    if session.input.read_until(b'\n', &mut bytes)? == 0 {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).trim().to_owned()))
}

/// Prompts for a comment that is required, saying `why` when it is left
/// empty; `None` when input ended.
fn prompt_comment(
    session: &mut Session<'_>,
    why: &str,
    out: &mut impl Write,
) -> io::Result<Option<String>> {
    loop {
        write!(out, "comment (required) > ")?;
        out.flush()?;
        let Some(comment) = read_answer(session)? else {
            writeln!(out)?;
            return Ok(None);
        };
        if !comment.is_empty() {
            return Ok(Some(comment));
        }
        writeln!(out, "{why}")?;
    }
}

/// The `--list` rendering: a summary line, then one section per state.
///
/// The state comes first: a reader of the list wants to know what is
/// not accepted, what went stale and what is vetoed. The queue's leaves-first
/// order therefore holds within each section, not across them — a stale leaf
/// is listed under `Stale` even when its not accepted parent is listed above it
/// under `Not accepted`. The interactive walk, which does not group, follows the
/// queue's order throughout.
///
/// `failing` is the holds that fail the overall result with no target to
/// show them on. They are counted in the summary and listed last, and while
/// there is one the list does not say that nothing needs review: no target
/// does, and the argument does not pass.
///
/// Every hold in force is listed: under `Holds in
/// force`, each with where it is in force, and those that fail the overall
/// result in a section of their own.
///
/// `tags` narrow what is listed below the summary, which they do not
/// narrow: the nodes that carry every tag, and the holds recorded on nodes
/// that carried them. The list says so while they are given.
fn write_queue(
    page: &PageData,
    view: &ArgumentView,
    (choice, verbose): (&QueueChoice, bool),
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    let queue = &page.queue;
    let failing = &page.snapshot.failing_holds;
    let mut summary = match (queue.items.len(), failing.is_empty()) {
        (0, true) => "nothing needs review".to_owned(),
        (0, false) => "no target needs review".to_owned(),
        (1, _) => "1 target needs review".to_owned(),
        (count, _) => format!("{count} targets need review"),
    };
    if !queue.blocked.is_empty() {
        let _ = write!(summary, ", {} blocked", queue.blocked.len());
    }
    match failing.len() {
        0 => {}
        1 => summary.push_str(", 1 hold fails the overall result"),
        count => {
            let _ = write!(summary, ", {count} holds fail the overall result");
        }
    }
    writeln!(out, "{summary}")?;
    let queue = &choice.arrange(view, queue);
    let holds: Vec<InForce<'_>> = holds_in_force(&page.snapshot.nodes, failing)
        .into_iter()
        .filter(|hold| choice.admits_hold(&hold.hold.tags, hold.hold.without_target))
        .collect();
    let failing: Vec<FailingHold> = failing
        .iter()
        .filter(|hold| choice.admits_hold(&hold.tags, hold.without_target))
        .cloned()
        .collect();
    if choice.filters() {
        writeln!(
            out,
            "{}",
            filter_line(
                choice,
                &listed(page, queue, (holds.len() + failing.len(), every_hold(page))),
                "the line above is"
            )
        )?;
    }
    if !(queue.items.is_empty() && queue.blocked.is_empty()) {
        writeln!(out)?;
        write_sections(
            queue,
            &[
                Group::NotAccepted,
                Group::ChangedSinceAccepted,
                Group::AcceptedByOthers,
                Group::OnHold,
                Group::Blocked,
            ],
            false,
            screen,
            out,
        )?;
    }
    if !holds.is_empty() {
        writeln!(out)?;
        let heading = format!("Holds in force ({})", holds.len());
        writeln!(
            out,
            "{}",
            screen.group(Group::OnHold).bold().apply_to(heading)
        )?;
        for InForce { hold, on, left_out } in &holds {
            writeln!(
                out,
                "  {} by {} on {}: {} ({})",
                screen.shown(&hold.id),
                screen.shown(&hold.by.to_string()),
                screen.shown(&hold.target),
                screen.shown(&hold.comment),
                screen.shown(&crate::eval::place_of_a_hold(hold.without_target, on))
            )?;
            for note in crate::eval::hold_notes(&hold.unmet, left_out.iter().copied()) {
                writeln!(out, "    {}", screen.shown(&note))?;
            }
        }
    }
    if !failing.is_empty() {
        writeln!(out)?;
        write_failing_holds(&failing, &page.snapshot.nodes, screen, out)?;
    }
    write_left_out(&left_out_shown(page, &choice.tags), verbose, screen, out)?;
    write_policy_not_formal(page.snapshot.policy_not_formal.as_ref(), screen, out)
}

/// What `inka eval` says of a policy that is not formal, in its lines
/// (`cli.md`, A policy that is not accepted), after everything else: a
/// reviewer who reads the list alone learns that no acceptance of a node
/// makes the argument established until the policy is accepted. Nothing
/// when the policy is formal. A filter does not narrow it.
fn write_policy_not_formal(
    not_formal: Option<&inka_core::policy::formal::NotFormal>,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    let Some(not_formal) = not_formal else {
        return Ok(());
    };
    writeln!(out)?;
    for line in inka_core::policy::formal::not_formal_lines(not_formal) {
        writeln!(out, "{}", screen.shown(&line))?;
    }
    Ok(())
}

/// The records the filters of the policy leave out, after the holds: with
/// `verbose`, a section of their own, each with the reason; without it,
/// how many, in one line. Nothing when there is none.
fn write_left_out(
    left_out: &[&LeftOutRecord],
    verbose: bool,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    if left_out.is_empty() {
        return Ok(());
    }
    writeln!(out)?;
    if !verbose {
        for line in crate::eval::left_out_lines(left_out, false) {
            writeln!(out, "{}", screen.shown(&line))?;
        }
        return Ok(());
    }
    let heading = format!("Records left out by the policy ({})", left_out.len());
    writeln!(
        out,
        "{}",
        screen.styled(Style::new().bold()).apply_to(heading)
    )?;
    for record in left_out {
        writeln!(
            out,
            "  {}",
            screen.shown(&inka_core::eval::left_out_entry(record))
        )?;
    }
    Ok(())
}

/// The records of `page` the filters of the policy leave out that `tags`
/// leave to list: those on a node that carries every tag, and the
/// releases of a hold recorded on a node that did. All of them when there
/// is no tag.
fn left_out_shown<'p>(page: &'p PageData, tags: &[String]) -> Vec<&'p LeftOutRecord> {
    let snapshot = &page.snapshot;
    let hold_tags = |id: &str| -> Option<&'p [String]> {
        snapshot
            .nodes
            .iter()
            .flat_map(|node| &node.holds)
            .find(|hold| hold.id == id)
            .map(|hold| hold.tags.as_slice())
            .or_else(|| {
                snapshot
                    .failing_holds
                    .iter()
                    .find(|hold| hold.id == id)
                    .map(|hold| hold.tags.as_slice())
            })
    };
    snapshot
        .left_out
        .iter()
        .filter(|record| match (&record.node, &record.hold) {
            (_, Some(hold)) => {
                hold_tags(hold).is_none_or(|carried| crate::eval::carries(carried, tags))
            }
            (Some(node), None) => snapshot
                .nodes
                .iter()
                .find(|known| &known.id == node)
                .is_none_or(|known| crate::eval::carries(&known.tags, tags)),
            (None, None) => true,
        })
        .collect()
}

/// A hold in force that does not fail the overall result, with the nodes
/// it is in force on.
struct InForce<'p> {
    hold: &'p inka_core::wire::HoldData,
    on: Vec<String>,
    /// The nodes of `on` whose `hold` rules leave it out, with those rules.
    left_out: Vec<(&'p str, &'p [String])>,
}

/// Every hold in force on a node of `nodes` that the page does not list as
/// failing the overall result, once each, in the order the nodes give them.
fn holds_in_force<'p>(nodes: &'p [NodeData], failing: &[FailingHold]) -> Vec<InForce<'p>> {
    let mut found: Vec<InForce<'_>> = Vec::new();
    for node in nodes {
        for hold in &node.holds {
            if failing.iter().any(|failing| failing.id == hold.id) {
                continue;
            }
            let left_out = (!hold.left_out_by.is_empty())
                .then_some((node.id.as_str(), hold.left_out_by.as_slice()));
            match found.iter_mut().find(|known| known.hold.id == hold.id) {
                Some(known) => {
                    known.on.push(node.id.clone());
                    known.left_out.extend(left_out);
                }
                None => found.push(InForce {
                    hold,
                    on: vec![node.id.clone()],
                    left_out: left_out.into_iter().collect(),
                }),
            }
        }
    }
    found
}

/// How many holds are in force, or fail the overall result, in `page`.
fn every_hold(page: &PageData) -> usize {
    let failing = &page.snapshot.failing_holds;
    holds_in_force(&page.snapshot.nodes, failing).len() + failing.len()
}

/// What a session says remains when it ends: the targets of `page` that
/// still take a decision, over the whole argument. A filter does not
/// narrow that figure; under one, how many of them carry the tags follows.
fn remaining_line(page: &PageData, view: &ArgumentView, choice: &QueueChoice) -> String {
    let taking = |queue: &ReviewQueue| {
        queue
            .items
            .iter()
            .filter(|item| item.state.takes_decision())
            .count()
    };
    let whole = taking(&page.queue);
    if !choice.filters() {
        return format!("targets remaining: {whole}");
    }
    let listed = taking(&choice.arrange(view, &page.queue));
    if choice.states.is_empty() && choice.namespaces.is_empty() {
        return format!(
            "targets remaining: {whole} ({listed} of them with {})",
            named_tags(&choice.tags)
        );
    }
    format!("targets remaining: {whole} ({listed} of them listed)")
}

/// What a filter leaves to list, in words: how many of the targets, and
/// how many of the holds, `holds` being those listed and those there are.
fn listed(page: &PageData, narrowed: &ReviewQueue, (holds, all_holds): (usize, usize)) -> String {
    format!(
        "{} of {} targets and {holds} of {all_holds} holds are listed",
        narrowed.items.len() + narrowed.blocked.len(),
        page.queue.items.len() + page.queue.blocked.len()
    )
}

/// The holds that fail the overall result, one to a line: the identifier a
/// release names the hold by, who placed it, on what, why, and why it fails.
/// Shown, not acted on: nothing here releases a hold or places it elsewhere.
/// `nodes` are the nodes of the page, which say where a `hold` rule leaves a
/// hold out.
fn write_failing_holds(
    failing: &[FailingHold],
    nodes: &[NodeData],
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    let heading = format!("Holds that fail the overall result ({})", failing.len());
    writeln!(
        out,
        "{}",
        screen.group(Group::OnHold).bold().apply_to(heading)
    )?;
    for hold in failing {
        write_failing_hold(hold, nodes, screen, out)?;
    }
    Ok(())
}

/// One hold that fails the overall result: the identifier a release names
/// it by, who placed it, on what and why, where it is in force, and why it
/// fails. A hold that fails for a branch it lost is still in force on the
/// nodes of `nodes` it climbed to, and the `hold` rules that leave it out
/// there are said under it, as under a hold that does not fail.
fn write_failing_hold(
    hold: &FailingHold,
    nodes: &[NodeData],
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    {
        let place = screen.shown(&crate::eval::place_of_a_hold(
            hold.without_target,
            &hold.in_force_on,
        ));
        writeln!(
            out,
            "  {} by {} on {}: {} ({place})",
            screen.shown(&hold.id),
            screen.shown(&hold.by.to_string()),
            screen.shown(&hold.target),
            screen.shown(&hold.comment),
        )?;
        writeln!(
            out,
            "    {}",
            screen
                .dim()
                .apply_to(screen.shown(&crate::eval::why_a_hold_fails(&hold.lost_at)))
        )?;
        let left_out = nodes.iter().filter_map(|node| {
            let on_node = node.holds.iter().find(|on_node| on_node.id == hold.id)?;
            (!on_node.left_out_by.is_empty())
                .then_some((node.id.as_str(), on_node.left_out_by.as_slice()))
        });
        for note in crate::eval::hold_notes(&hold.unmet, left_out) {
            writeln!(out, "    {}", screen.shown(&note))?;
        }
    }
    Ok(())
}

/// The state a bind of a project whose evidence is not imported
/// is in, beside its place in the queue: it takes a hold, an abstain and, on
/// the con side, a dismissal, and no accept or resolved.
const EVIDENCE_NOT_THERE: &str = "evidence not there";

/// One line of a section: the target, and what its state adds to the heading;
/// the lines of `more` follow it, under the detail: one for each further
/// reason a blocked target is blocked for.
struct Row {
    target: String,
    detail: Option<String>,
    more: Vec<String>,
}

/// The targets of each of `groups` under a heading that names the state and
/// counts them, sections separated by a blank line and empty ones omitted.
/// The details share one column across sections.
///
/// `--list` shows every group. The interactive loop shows, as its `prelude`,
/// the blocked targets and the declined ones it will not prompt on: those the
/// reviewer has already judged.
fn write_sections(
    queue: &ReviewQueue,
    groups: &[Group],
    prelude: bool,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    let sections: Vec<(Group, Vec<Row>)> = groups
        .iter()
        .map(|&group| (group, section_rows(queue, group, prelude, screen)))
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    let column = sections
        .iter()
        .flat_map(|(_, rows)| rows)
        .filter(|row| row.detail.is_some())
        .map(|row| measure_text_width(&row.target))
        .max()
        .unwrap_or(0);

    for (index, (group, rows)) in sections.iter().enumerate() {
        if index > 0 {
            writeln!(out)?;
        }
        let heading = format!("{} ({})", group.heading(), rows.len());
        writeln!(out, "{}", screen.group(*group).bold().apply_to(heading))?;
        for row in rows {
            match &row.detail {
                Some(detail) => writeln!(
                    out,
                    "  {}  {}",
                    pad_str(&row.target, column, Alignment::Left, None),
                    screen.dim().apply_to(detail)
                )?,
                None => writeln!(out, "  {}", row.target)?,
            }
            for line in &row.more {
                writeln!(
                    out,
                    "  {}  {}",
                    pad_str("", column, Alignment::Left, None),
                    screen.dim().apply_to(line)
                )?;
            }
        }
    }
    Ok(())
}

fn section_rows(queue: &ReviewQueue, group: Group, prelude: bool, screen: Screen) -> Vec<Row> {
    if group == Group::Blocked {
        return queue
            .blocked
            .iter()
            .map(|item| {
                // One reason to a line, who holds it after the last.
                let mut lines: Vec<String> = item
                    .reasons
                    .iter()
                    .map(|reason| blocked_line(reason, screen))
                    .collect();
                if let (Some(held), Some(last)) =
                    (held_line(&item.held_by, screen), lines.last_mut())
                {
                    *last = format!("{last}; {held}");
                }
                let mut lines = lines.into_iter();
                Row {
                    target: screen.target(item.mode, &item.id),
                    detail: lines.next(),
                    more: lines.collect(),
                }
            })
            .collect();
    }
    queue
        .items
        .iter()
        .filter(|item| Group::of(&item.state) == group)
        // The prelude lists what the walk will not prompt on.
        .filter(|item| !(prelude && item.state.takes_decision()))
        .map(|item| {
            let detail = state_detail(&item.state, screen);
            // A bind whose evidence is not there says so, and why, on a line
            // of its own.
            let evidence = item
                .without_evidence
                .as_ref()
                .map(|reason| format!("{EVIDENCE_NOT_THERE}: {}", blocked_line(reason, screen)));
            let (detail, more) = match (detail, evidence) {
                (Some(detail), Some(evidence)) => (Some(detail), vec![evidence]),
                (None, evidence) => (evidence, Vec::new()),
                (detail, None) => (detail, Vec::new()),
            };
            Row {
                target: screen.target(item.mode, &item.id),
                detail,
                more,
            }
        })
        .collect()
}

/// What the header of a target says beside its place and its name.
struct Heading {
    /// The side of the node, which a project names: what an
    /// accept, a resolved and a hold mean depends on it.
    side: Option<Side>,
    /// The state, in words.
    state: &'static str,
    /// The group whose hue the state and the frame take.
    group: Group,
    /// What the state says beyond its name.
    detail: Option<String>,
    /// Each rule of the policy that applies to the node and that its
    /// acceptances do not meet, as `inka eval` says it: said under the
    /// state, one to a line.
    rules_not_met: Vec<String>,
    /// Why the evidence of a bind of a project is not there:
    /// said as a state of its own after the queue's, with why under it.
    without_evidence: Option<BlockedReason>,
}

/// [`write_target`] under the heading given: `content` is the local view of
/// `node`, as the page carries it.
fn write_shown(
    node: &ViewNode,
    heading: &Heading,
    (position, total): (usize, usize),
    content: &LocalContent,
    statuses: &Statuses<'_>,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    let group = heading.group;
    let rule = screen.dim();
    // The side is spelled out; its colour only repeats it.
    let side = heading.side.map_or_else(String::new, |side| {
        format!(
            "{} {} ",
            screen.side(side).apply_to(side.name()),
            rule.apply_to("──")
        )
    });
    // A bind whose evidence is not there says so as a state of its own.
    let evidence = heading
        .without_evidence
        .as_ref()
        .map_or_else(String::new, |_| {
            format!(
                "{} {} ",
                rule.apply_to("──"),
                screen.group(Group::Blocked).apply_to(EVIDENCE_NOT_THERE)
            )
        });
    let header = format!(
        "{} [{position}/{total}] {} {} {side}{} {evidence}",
        rule.apply_to("──"),
        screen.target(node.mode, &node.id),
        rule.apply_to("──"),
        screen.group(group).apply_to(heading.state)
    );
    let fill = screen.width.saturating_sub(measure_text_width(&header));
    writeln!(out, "\n{header}{}", rule.apply_to("─".repeat(fill)))?;
    if let Some(detail) = &heading.detail {
        writeln!(out, "   {}", screen.group(group).apply_to(detail))?;
    }
    for rule in &heading.rules_not_met {
        writeln!(
            out,
            "   {}",
            screen.group(group).apply_to(screen.shown(rule))
        )?;
    }
    if let Some(reason) = &heading.without_evidence {
        writeln!(
            out,
            "   {}",
            screen
                .group(Group::Blocked)
                .apply_to(blocked_line(reason, screen))
        )?;
    }
    writeln!(out)?;

    write_comment(content.comment.as_deref(), screen, out)?;
    write_description(&content.description, group, screen, out)?;
    if let Some(evidence) = &content.evidence {
        let quoted = format!("\"{}\"", evidence.target);
        write_property(
            evidence.comment.as_deref(),
            evidence.property(),
            &quoted,
            screen,
            out,
        )?;
        if let Some(body) = &evidence.body {
            write_body(body, screen, out)?;
        }
    }
    // The lists under the names the DSL gives them.
    if let Some(children) = &content.children {
        let name = Property::Supporters.name();
        write_list(name, children, statuses, screen, out)?;
    }
    if let Some(defeaters) = &content.defeaters {
        let name = Property::Defeaters.name();
        write_list(name, defeaters, statuses, screen, out)?;
    }
    if let Some(deadline) = &content.deadline {
        write_property(
            deadline.until_comment.as_deref(),
            Property::Until,
            &deadline.until,
            screen,
            out,
        )?;
        if let Some(promote) = &deadline.promote {
            write_property(
                promote.comment.as_deref(),
                Property::Promote,
                promote.mode.name(),
                screen,
                out,
            )?;
        }
    }
    write_items(&content.items, screen, out)?;
    writeln!(out)
}

/// What a terminal says in the place of the image of a figure.
pub(crate) const IMAGE_NOT_SHOWN: &str =
    "the image is not shown in a terminal: open the file to see what you judge";

/// The items the target reaches — the terms, figures and tables its
/// description refers to, and those their bodies refer to — as a tree under
/// `items`, in the order the view hash numbers them: each under the comment
/// on it, in a frame that carries its kind, its id and its display name in
/// the top edge and its body inside, in full: an acceptance of the target
/// binds to it. A line wider than the terminal is wrapped, never cut.
///
/// A terminal shows no image. The foot of a figure's frame names the file,
/// its type and the digest the acceptance binds to, and says that the image
/// is to be looked at in the file.
fn write_items(items: &[ItemContent], screen: Screen, out: &mut impl Write) -> io::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    // Two columns of indent, three of guide, then the frame's own four.
    let width = screen.width.saturating_sub(2 + 3 + 4);
    let entries = items.iter().map(|item| {
        let mut lines = comment_lines(item.comment.as_deref(), screen);
        let title = format!(
            "{} {} {} \"{}\"",
            item.kind.name(),
            screen.id().apply_to(screen.shown(&item.id)),
            screen.dim().apply_to("──"),
            screen.shown(&item.name)
        );
        let footer = item.figure.as_ref().map_or_else(Vec::new, |figure| {
            [
                format!("file: {} ({})", figure.path, figure.media_type),
                figure.digest.clone(),
                IMAGE_NOT_SHOWN.to_owned(),
            ]
            .iter()
            .flat_map(|line| wrap(line, width, screen))
            .collect()
        });
        lines.extend(frame(
            &wrap(&item.body, width, screen),
            Some(&title),
            &footer,
            Frame::Child,
            screen,
        ));
        Tree::new(lines.join("\n")).with_multiline(true)
    });
    let tree = Tree::new(screen.key().apply_to("items:").to_string())
        .with_glyphs(GUIDES)
        .with_leaves(entries);
    for line in tree.to_string().lines() {
        writeln!(out, "  {line}")?;
    }
    Ok(())
}

/// The narrowest a description is wrapped to, however small the terminal.
const MIN_TEXT_WIDTH: usize = 20;

/// The guides that hang each entry under its list, the way a file
/// explorer draws a directory's entries.
const GUIDES: GlyphPalette = GlyphPalette {
    middle_item: "├",
    last_item: "└",
    item_indent: "─ ",
    middle_skip: "│",
    last_skip: " ",
    skip_indent: "  ",
};

/// The description the decision judges, wrapped to the terminal in the
/// frame that marks it as the subject.
fn write_description(
    text: &str,
    group: Group,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    // Two columns of indent, then a border and a space on either side.
    let lines = wrap(text, screen.width.saturating_sub(2 + 4), screen);
    for line in frame(&lines, None, &[], Frame::Subject(group), screen) {
        writeln!(out, "  {line}")?;
    }
    Ok(())
}

/// The two frames a target is drawn with. The description under judgement
/// gets a double one in the colour of its review state so it stands out from
/// the children around it, which get a light, dim one; the double line
/// carries the difference when colour is off.
#[derive(Clone, Copy)]
enum Frame {
    Subject(Group),
    Child,
}

impl Frame {
    /// The corners clockwise from the top left, the horizontal and the
    /// vertical edge, then the two ends of the rule above a footer.
    const fn glyphs(self) -> [char; 8] {
        match self {
            Frame::Subject(_) => ['╔', '╗', '╝', '╚', '═', '║', '╟', '╢'],
            Frame::Child => ['╭', '╮', '╯', '╰', '─', '│', '├', '┤'],
        }
    }

    /// The line of the rule above a footer: always a light one, so a double
    /// frame is not cut in two.
    const RULE: char = '─';

    fn style(self, screen: Screen) -> Style {
        match self {
            Frame::Subject(group) => screen.group(group).bold(),
            Frame::Child => screen.dim(),
        }
    }
}

/// `lines` in a frame as wide as the longest of them, with `title` — already
/// styled — set into the top edge when there is one. A `footer` that is not
/// empty follows the lines under a rule across the frame.
fn frame(
    lines: &[String],
    title: Option<&str>,
    footer: &[String],
    kind: Frame,
    screen: Screen,
) -> Vec<String> {
    let [
        top_left,
        top_right,
        bottom_right,
        bottom_left,
        horizontal,
        vertical,
        rule_left,
        rule_right,
    ] = kind.glyphs();
    let edge = |length: usize| horizontal.to_string().repeat(length);
    let title_width = title.map_or(0, measure_text_width);
    let inner = lines
        .iter()
        .chain(footer)
        .map(|line| measure_text_width(line))
        // A titled edge needs a dash on either side of ` title `.
        .chain(title.map(|_| title_width + 2))
        .max()
        .unwrap_or(0);
    let border = kind.style(screen);
    let top = match title {
        Some(title) => format!(
            "{} {title} {}",
            border.apply_to(format!("{top_left}{horizontal}")),
            border.apply_to(format!("{}{top_right}", edge(inner - title_width - 1)))
        ),
        None => border
            .apply_to(format!("{top_left}{}{top_right}", edge(inner + 2)))
            .to_string(),
    };
    let row = |line: &String| {
        format!(
            "{} {} {}",
            border.apply_to(vertical),
            pad_str(line, inner, Alignment::Left, None),
            border.apply_to(vertical)
        )
    };
    let mut framed = vec![top];
    framed.extend(lines.iter().map(row));
    if !footer.is_empty() {
        let rule = Frame::RULE.to_string().repeat(inner + 2);
        framed.push(
            border
                .apply_to(format!("{rule_left}{rule}{rule_right}"))
                .to_string(),
        );
        framed.extend(footer.iter().map(row));
    }
    framed.push(
        border
            .apply_to(format!("{bottom_left}{}{bottom_right}", edge(inner + 2)))
            .to_string(),
    );
    framed
}

/// A list property — the supporters or the defeaters — as a tree under its
/// `name`: each listed node hangs from a guide with the comment on its entry
/// and then its description, wrapped to the terminal in a frame that carries
/// its id in the top edge.
///
/// The top edge also carries the child's status, after the id, and what the
/// status needs said beyond its name stands under a rule at the foot of the
/// frame: every reason a blamed child fails on, or how many blamed nodes lie
/// below one that is not established. An established child gets no foot.
fn write_list(
    name: &str,
    children: &ChildrenContent,
    statuses: &Statuses<'_>,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    write_comment(children.comment.as_deref(), screen, out)?;

    // Two columns of indent, three of guide, then the frame's own four.
    let width = screen.width.saturating_sub(2 + 3 + 4);
    let entries = children.entries.iter().map(|child| {
        let description = child.description.as_deref().unwrap_or("(not defined)");
        let mut lines = comment_lines(child.comment.as_deref(), screen);
        let id = screen.id().apply_to(screen.shown(&child.id)).to_string();
        let standing = statuses.get(child.id.as_str());
        let title = match standing {
            Some(node) => format!(
                "{id} {} {}",
                screen.dim().apply_to("──"),
                screen
                    .status(&node.status)
                    .apply_to(status_name(&node.status))
            ),
            None => id,
        };
        let footer = standing.map_or_else(Vec::new, |node| status_footer(node, width, screen));
        lines.extend(frame(
            &wrap(description, width, screen),
            Some(&title),
            &footer,
            Frame::Child,
            screen,
        ));
        Tree::new(lines.join("\n")).with_multiline(true)
    });
    let tree = Tree::new(screen.key().apply_to(format!("{name}:")).to_string())
        .with_glyphs(GUIDES)
        .with_leaves(entries);
    for line in tree.to_string().lines() {
        writeln!(out, "  {line}")?;
    }
    Ok(())
}

/// The contract body of a test, under its reference, in full: an acceptance
/// of the bind binds to it. It is source, so its lines and indentation are
/// kept; a line wider than the terminal is wrapped, never cut.
fn write_body(body: &str, screen: Screen, out: &mut impl Write) -> io::Result<()> {
    // Two columns of indent, two more under the reference, then the frame's four.
    let width = screen.width.saturating_sub(2 + 2 + 4);
    let title = screen.dim().apply_to("body").to_string();
    for line in frame(
        &wrap(&normalize::evidence_body(body), width, screen),
        Some(&title),
        &[],
        Frame::Child,
        screen,
    ) {
        writeln!(out, "    {line}")?;
    }
    Ok(())
}

/// One `key: value` property line under the comment attached to it.
fn write_property(
    comment: Option<&str>,
    property: Property,
    value: &str,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    write_comment(comment, screen, out)?;
    writeln!(
        out,
        "  {} {}",
        screen.key().apply_to(format!("{}:", property.name())),
        screen.shown(value)
    )
}

/// A comment written above the property it is attached to.
fn write_comment(text: Option<&str>, screen: Screen, out: &mut impl Write) -> io::Result<()> {
    for line in comment_lines(text, screen) {
        writeln!(out, "  {line}")?;
    }
    Ok(())
}

/// A comment as `//` lines, `//` alone for an empty line.
fn comment_lines(text: Option<&str>, screen: Screen) -> Vec<String> {
    let style = screen.dim();
    text.into_iter()
        .flat_map(lines)
        .map(|line| {
            let line = screen.shown(line);
            let comment = if line.is_empty() {
                "//".to_owned()
            } else {
                format!("// {line}")
            };
            style.apply_to(comment).to_string()
        })
        .collect()
}

/// The lines of `text`, which end at a line feed and at nothing else: a
/// carriage return is a character to show, not part of a line ending.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    (!text.is_empty())
        .then(|| text.split('\n'))
        .into_iter()
        .flatten()
}

/// `text` as the terminal shows it ([`Screen::shown`]), wrapped to `width`
/// columns, never narrower than [`MIN_TEXT_WIDTH`]. The line breaks of the
/// source are kept. A tab has no width a frame could be aligned to, so it
/// becomes spaces.
fn wrap(text: &str, width: usize, screen: Screen) -> Vec<String> {
    let clean: Vec<String> = lines(text)
        .map(|line| screen.shown(line).replace('\t', "    "))
        .collect();
    let mut wrapped: Vec<String> = textwrap::wrap(&clean.join("\n"), width.max(MIN_TEXT_WIDTH))
        .into_iter()
        .map(std::borrow::Cow::into_owned)
        .collect();
    if screen.color {
        keep_reverse_within_lines(&mut wrapped);
    }
    wrapped
}

/// Reverse video on and off, as [`Screen::stand_in`] writes them.
const REVERSE_ON: &str = "\u{1b}[7m";
const REVERSE_OFF: &str = "\u{1b}[27m";

/// Ends, on each line of `lines`, the reverse video a stand-in the wrap
/// broke left on, and takes it up again on the next line: a frame is drawn
/// around each line, and its border must not be in the style of a stand-in,
/// nor may the rest of the stand-in lose it.
///
/// Every such sequence in the lines is one a stand-in was given: an escape
/// of the text itself was made a stand-in before.
fn keep_reverse_within_lines(lines: &mut [String]) {
    let mut reversed = false;
    for line in lines {
        let on = line.rfind(REVERSE_ON);
        let off = line.rfind(REVERSE_OFF);
        let left_on = match (on, off) {
            (Some(on), Some(off)) => on > off,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => reversed,
        };
        // A sequence the break left alone at an end of a line styles
        // nothing there: it is taken away, not paired.
        if reversed {
            if line.starts_with(REVERSE_OFF) {
                line.replace_range(..REVERSE_OFF.len(), "");
            } else {
                line.insert_str(0, REVERSE_ON);
            }
        }
        if left_on {
            if line.ends_with(REVERSE_ON) {
                line.truncate(line.len() - REVERSE_ON.len());
            } else {
                line.push_str(REVERSE_OFF);
            }
        }
        reversed = left_on;
    }
}

/// A status as `inka eval` and the web UI spell it.
const fn status_name(status: &Status) -> &'static str {
    match status {
        Status::Established => "established",
        Status::Blamed { .. } => "blamed",
        Status::Unestablished => "not established",
        Status::DefeaterResolved => "defeater resolved",
        Status::DefeaterStanding { .. } => "defeater standing",
    }
}

/// What a child's status says beyond its name: each reason it is blamed, in
/// the words of `inka eval`, or how many of the nodes below it are. Which
/// nodes those are is read in the child's own local view.
///
/// A declined structure says who declined it and not why. The comment on
/// such a decline argues about how the structure is built from its own
/// children, which the parent's local view does not show: quoted there it
/// would read as a remark on the parent's content. It is read in the
/// structure's own local view.
fn status_detail(node: &NodeData) -> Vec<String> {
    let own = |reasons: &[BlameReason]| -> Vec<String> {
        reasons
            .iter()
            .map(|reason| match reason {
                BlameReason::OnHold { by, .. } if node.mode == Mode::Structure => {
                    format!("on hold by {by}")
                }
                reason => reason.to_string(),
            })
            .collect()
    };
    match &node.status {
        Status::Established | Status::DefeaterResolved => Vec::new(),
        Status::Unestablished => vec![match node.blamed_below {
            1 => "1 node below it is blamed".to_owned(),
            count => format!("{count} nodes below it are blamed"),
        }],
        // It stands through a cause of its own, or only because nothing it
        // lists defeats it yet.
        Status::DefeaterStanding { reasons } if reasons.is_empty() => {
            vec!["nothing it lists defeats it yet".to_owned()]
        }
        Status::Blamed { reasons } | Status::DefeaterStanding { reasons } => own(reasons),
    }
}

/// The foot of a child's frame: its [`status_detail`] wrapped to `width`.
/// Several reasons are set apart as a list, each wrapped under its own dash,
/// so where one ends and the next begins does not depend on the wrapping.
fn status_footer(node: &NodeData, width: usize, screen: Screen) -> Vec<String> {
    let details = status_detail(node);
    if let [detail] = details.as_slice() {
        return wrap(detail, width, screen);
    }
    details
        .iter()
        .flat_map(|detail| {
            wrap(detail, width.saturating_sub(2), screen)
                .into_iter()
                .enumerate()
                .map(|(index, line)| {
                    let lead = if index == 0 { "- " } else { "  " };
                    format!("{lead}{line}")
                })
        })
        .collect()
}

/// What a state says beyond its name: who accepted an earlier version, or
/// who declined. A not accepted target has nothing to add.
///
/// A hold says what ends it wherever it is shown, also where the target is
/// offered for a decision: neither an acceptance nor an edit ends a hold, and
/// a reviewer about to record one should know.
fn state_detail(state: &QueueState, screen: Screen) -> Option<String> {
    match state {
        QueueState::NotAccepted => None,
        QueueState::ChangedSinceAccepted { by: approvers } => Some(format!(
            "{} accepted an earlier version",
            screen.shown(&judge::list(approvers))
        )),
        QueueState::AcceptedByOthers { by: approvers } => {
            Some(format!("by {}", screen.shown(&judge::list(approvers))))
        }
        QueueState::OnHold { by, .. } => Some(format!(
            "by {} ({HOLD_ENDS})",
            screen.shown(&judge::list(by))
        )),
    }
}

/// What ends a hold, as a target on hold says it.
// Nothing writes a release yet, so no command is named.
const HOLD_ENDS: &str = "until a release of the hold; neither an acceptance nor an edit ends it";

/// The hold on a blocked target, when one is in force on it.
fn held_line(held_by: &[Judge], screen: Screen) -> Option<String> {
    (!held_by.is_empty()).then(|| {
        format!(
            "on hold by {} until a release of the hold",
            screen.shown(&judge::list(held_by))
        )
    })
}

fn blocked_line(reason: &BlockedReason, screen: Screen) -> String {
    match reason {
        BlockedReason::MissingEvidence { target } => {
            format!(
                "no imported test evidence provides `{}`",
                screen.shown(target)
            )
        }
        BlockedReason::NoEvidenceConfigured { target } => format!(
            "the project imports no test evidence: nothing provides `{}`",
            screen.shown(target)
        ),
        BlockedReason::VeriqNotEvaluated => "veriq evidence is not evaluated yet".to_owned(),
        BlockedReason::OnNeitherSide => {
            "no objective reaches it, so it is on neither side and takes no record".to_owned()
        }
        BlockedReason::UntilExpired { until } => {
            format!(
                "acceptances no longer count: the current phase is past until:{}",
                screen.shown(until)
            )
        }
    }
}

/// Reports one unanchored error through the shared rendering path.
fn fail(message: &str, err: &mut impl Write, color: bool) -> io::Result<Outcome> {
    let diagnostics = Diagnostics {
        errors: vec![Error::unanchored(message.to_owned())],
        warnings: Vec::new(),
    };
    render(&SourceMap::new(), &diagnostics, err, color)?;
    Ok(Outcome::Failed)
}

/// The current instant in the record spelling, truncated to whole seconds.
///
/// # Panics
///
/// Panics if the system clock reports an instant outside jiff's range, which
/// no real clock does.
#[must_use]
pub fn now() -> Timestamp {
    let second = jiff::Timestamp::now().as_second();
    let instant = jiff::Timestamp::from_second(second).expect("the clock is in jiff's range");
    instant
        .to_string()
        .parse()
        .expect("jiff prints the record spelling")
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::VecDeque;

    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Cursor;

    use inka_core::hash::LocalView;
    use inka_core::view::{Evidence, EvidenceKind, NodeComments};

    /// An uncoloured screen of a fixed width.
    const PLAIN: Screen = Screen {
        color: false,
        width: 60,
    };

    /// Writes the three-node scenario project and returns its directory.
    fn scenario_project() -> tempfile::TempDir {
        project_with(
            "objective root {\n  ```\n  the root claim\n  ```\n  supporters: branch\n}\n\n\
             structure branch {\n  ```\n  the branch claim\n  ```\n  supporters: leaf\n}\n\n\
             fiat leaf {\n  ```\n  taken as given\n  ```\n}\n",
        )
    }

    /// Writes a one-file project holding `argument` and returns its directory.
    fn project_with(argument: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"review-scenario\"\n\n[values]\nfiles = []\n",
        )
        .expect("the manifest writes");
        fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
        fs::write(dir.path().join("argument/arg.inka"), argument).expect("the argument writes");
        dir
    }

    /// Gives the project at `dir` the phases `order`, with `current` the
    /// current one, in a policy that declares nothing else and is formal:
    /// `inka.toml` names the policy file when it does not yet, and `founder`
    /// accepts each part of the policy that changed — as a first version
    /// when the project had no policy, and to replace the version that was
    /// in the file when it had one. A project without a policy has no
    /// phases, and one whose policy is not formal is not established.
    fn phases(dir: &Path, order: &[&str], current: &str) {
        use inka_core::argument::load_argument;
        use inka_core::recording::{PartOperation, Replaced, apply_on_part};

        const POLICY: &str = "project.inkapolicy";
        let manifest = dir.join("inka.toml");
        let text = fs::read_to_string(&manifest).expect("the manifest reads");
        let before = if text.contains("[policy]") {
            load_argument(dir)
                .ok()
                .and_then(|argument| argument.policy_canonical)
        } else {
            fs::write(
                &manifest,
                format!("{text}\n[policy]\nfile = \"{POLICY}\"\n"),
            )
            .expect("the manifest writes");
            None
        };
        fs::write(
            dir.join(POLICY),
            format!("phases {{ {} }}\n\ncurrent {current}\n", order.join(", ")),
        )
        .expect("the policy writes");

        let argument = load_argument(dir)
            .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
        let policy = argument.policy_canonical.as_ref().expect("a policy");
        let store = dir.join(inka_core::records::RECORDS_DIR);
        let storage = inka_core::storage::WorkingTree::new(dir);
        let reviewer = inka_core::review::Reviewer {
            storage: &storage,
            records_dir: &store,
            approver: "founder",
            phase: &argument.manifest.phases.current,
            policy_canonical: Some(policy),
            frontend: Frontend::Review,
            issuers: inka_core::identity::Issuers::shipped(),
            device: None,
        };
        let replaced = before
            .as_ref()
            .map_or(Replaced::None, |before| Replaced::Version(before.version));
        let changed = policy.parts.iter().filter(|part| {
            before
                .as_ref()
                .is_none_or(|before| !before.parts.contains(part))
        });
        for part in changed {
            let operation = PartOperation::Accept {
                part: part.name.clone(),
                comment: None,
            };
            let timestamp = "2026-10-31T00:00:00Z".parse().expect("a valid timestamp");
            apply_on_part(&reviewer, operation, replaced, timestamp)
                .unwrap_or_else(|error| panic!("founder accepts {}: {error}", part.name));
        }
    }

    /// Runs the interactive form against `dir` with `answers` as scripted
    /// terminal input, returning the outcome and the captured stdout.
    fn run_interactive_bytes(dir: &Path, answers: &[u8]) -> (Outcome, String) {
        run_interactive_as("alice", dir, answers)
    }

    /// As [`run_interactive_bytes`], reviewing as `approver`.
    fn run_interactive_as(approver: &str, dir: &Path, answers: &[u8]) -> (Outcome, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Interactive { all: false },
        };
        let mut input = Cursor::new(answers.to_owned());
        let mut now = || -> Timestamp {
            "2026-11-01T00:00:00Z"
                .parse()
                .expect("the fixed instant parses")
        };
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("the transcript is UTF-8"),
        )
    }

    /// The happy-path wrapper: the loop itself must succeed.
    fn run_interactive(dir: &Path, answers: &str) -> String {
        let (outcome, transcript) = run_interactive_bytes(dir, answers.as_bytes());
        assert!(
            matches!(outcome, Outcome::Ok),
            "the loop itself succeeds:\n{transcript}"
        );
        transcript
    }

    fn record_lines(dir: &Path) -> Vec<String> {
        fs::read_to_string(dir.join("records/alice.jsonl"))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// The records of `approver` in `dir`, each parsed.
    fn records_of(dir: &Path, approver: &str) -> Vec<serde_json::Value> {
        fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
            .map(|text| {
                text.lines()
                    .map(|line| serde_json::from_str(line).expect("a record is JSON"))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_target_an_acceptance_has_already_settled_leaves_the_walk() {
        // Arrange: `leaf` and `twin` say the same thing, so an acceptance of
        // one counts for the other.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf, twin\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat twin {\n    ```\n    taken as given\n    ```\n}\n",
        );

        // Act: accept whatever comes up.
        let (outcome, transcript) = run_interactive_as("alice", dir.path(), b"a\na\na\n");

        // Assert: three targets to begin with. The acceptance of the leaf
        // settles the twin, which leaves the walk and is said to; the root
        // is the second of two, and nothing is refused.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(transcript.contains("[1/3] fiat:leaf"), "{transcript}");
        assert!(
            transcript
                .contains("recorded accept of fiat:leaf\nfiat:twin needs no decision any more\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("] fiat:twin"), "{transcript}");
        assert!(transcript.contains("[2/2] objective:root"), "{transcript}");
        assert!(
            transcript.contains("recorded accept of objective:root"),
            "{transcript}"
        );
        assert!(!transcript.contains("already has a record"), "{transcript}");
        assert!(
            transcript.ends_with("decisions recorded: 2; targets remaining: 0\n"),
            "{transcript}"
        );
        let written: Vec<String> = records_of(dir.path(), "alice")
            .iter()
            .map(|record| record["target"].as_str().expect("a target").to_owned())
            .collect();
        assert_eq!(written, ["fiat:leaf", "objective:root"]);
    }

    #[test]
    fn a_skipped_target_that_a_later_acceptance_settles_is_not_counted_as_remaining() {
        // Arrange: `leaf` and `twin` say the same thing.
        let argument = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf, twin\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat twin {\n    ```\n    taken as given\n    ```\n}\n";
        let dir = project_with(argument);

        // Act: skip the leaf, accept the twin and the root.
        let (outcome, transcript) = run_interactive_as("alice", dir.path(), b"s\na\na\n");

        // Assert: the acceptance of the twin settles the leaf, which was
        // shown and skipped: it is not walked again, nothing is said of it,
        // and nothing remains.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(transcript.contains("[1/3] fiat:leaf"), "{transcript}");
        assert!(transcript.contains("[2/3] fiat:twin"), "{transcript}");
        assert!(transcript.contains("[3/3] objective:root"), "{transcript}");
        assert!(
            !transcript.contains("needs no decision any more"),
            "{transcript}"
        );
        assert!(
            transcript.ends_with("decisions recorded: 2; targets remaining: 0\n"),
            "{transcript}"
        );

        // A skipped target that nothing settles is still counted: here the
        // root, skipped, with the leaf accepted and the twin settled by it.
        let other = project_with(argument);
        let (_, transcript) = run_interactive_as("alice", other.path(), b"a\ns\n");
        assert!(
            transcript.contains("fiat:twin needs no decision any more"),
            "{transcript}"
        );
        assert!(
            transcript.ends_with("decisions recorded: 1; targets remaining: 1\n"),
            "{transcript}"
        );
        // And skipping everything leaves everything.
        let untouched = project_with(argument);
        let (_, transcript) = run_interactive_as("alice", untouched.path(), b"s\ns\ns\n");
        assert!(
            transcript.ends_with("decisions recorded: 0; targets remaining: 3\n"),
            "{transcript}"
        );
    }

    #[test]
    fn a_counterclaim_that_stands_says_why_where_the_node_it_hangs_from_is_shown() {
        // Arrange: a counterclaim that lists nothing, accepted with the
        // rest. Nothing can defeat it, so it stands and stops the root.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    too strong\n    ```\n}\n",
        );
        run_interactive(dir.path(), "a\na\na\n");

        // Act: bob walks to the root, whose local view lists the
        // counterclaim.
        let (_, bob) = run_interactive_as("bob", dir.path(), b"s\ns\ns\nq\n");

        // Assert: the counterclaim is shown standing, with its reason, and
        // not as failing through nodes below it, of which it has none.
        let root = bob
            .split_once("] objective:root")
            .expect("the root comes up")
            .1;
        assert!(root.contains("defeater standing"), "{bob}");
        assert!(!root.contains("blamed"), "{bob}");
        assert!(root.contains("the counterclaim stands"), "{bob}");
        assert!(!bob.contains("0 nodes below it are blamed"), "{bob}");
    }

    #[test]
    fn a_single_decision_is_not_recorded_when_another_approver_s_file_gains_a_line_meanwhile() {
        // Arrange: bob has a record; a second line lands in his file after
        // the single form has read the store, before it records.
        let dir = scenario_project();
        run_interactive_as("bob", dir.path(), b"a\nq\n");
        let theirs = dir.path().join("records").join("bob.jsonl");
        let doubled = fs::read_to_string(&theirs)
            .expect("bob's file reads")
            .repeat(2);
        let request = Request {
            approver: "alice".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Single {
                decision: Decision::Accept {
                    target: "leaf".to_owned(),
                    comment: None,
                    until: None,
                },
            },
        };
        let mut input = Cursor::new(Vec::new());
        let mut now = || -> Timestamp {
            fs::write(&theirs, &doubled).expect("bob's file gains a line");
            "2026-11-01T00:00:00Z"
                .parse()
                .expect("the fixed instant parses")
        };
        let session = Session {
            input: &mut input,
            input_is_tty: false,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());

        // Act
        let outcome = run(dir.path(), &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");

        // Assert
        assert!(matches!(outcome, Outcome::Failed));
        assert_eq!(
            String::from_utf8(err).expect("UTF-8"),
            format!(
                "error: {} changed after it was read; nothing was recorded\n",
                theirs.display()
            )
        );
        assert_eq!(out, b"");
        assert_eq!(record_lines(dir.path()), [] as [String; 0]);
        let own = dir.path().join("records").join("alice.jsonl");
        assert!(!own.exists(), "no record file is created");
    }

    /// Runs the interactive form as `approver` with `answers`, reading the
    /// clock from `now`, which the session asks once for every decision it
    /// is about to record: a test changes the project there, between what
    /// the session read and what it writes. Returns the outcome, the
    /// transcript and what went to standard error.
    fn run_session(
        approver: &str,
        dir: &Path,
        answers: &[u8],
        now: &mut dyn FnMut() -> Timestamp,
    ) -> (Outcome, String, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Interactive { all: false },
        };
        let mut input = Cursor::new(answers.to_owned());
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("the transcript is UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        )
    }

    /// Records `operation` as `approver` the way another interactive
    /// session would: on a reading of the project of its own, at `instant`.
    fn record_from_elsewhere(
        dir: &Path,
        approver: &str,
        operation: inka_core::recording::Operation,
        instant: &str,
    ) {
        let storage = WorkingTree::new(dir);
        let argument = load_argument_with(dir, &storage).expect("the project loads");
        let store = records::store_dir(dir);
        let reviewer = Reviewer {
            storage: &storage,
            records_dir: &store,
            approver,
            phase: &argument.manifest.phases.current,
            policy_canonical: argument.policy_canonical.as_ref(),
            frontend: Frontend::Review,
            issuers: inka_core::identity::Issuers::shipped(),
            device: None,
        };
        inka_core::recording::apply(
            &reviewer,
            &argument.view,
            &argument.evidence,
            None,
            operation,
            instant.parse().expect("the instant parses"),
        )
        .expect("the other reviewer's record is written");
    }

    #[test]
    fn accepting_every_target_interactively_records_three_decisions() {
        // Arrange
        let dir = scenario_project();

        // Act
        let transcript = run_interactive(dir.path(), "a\na\na\n");

        // Assert: the queue runs leaves first — leaf, branch, root.
        assert!(transcript.contains("[1/3] fiat:leaf"));
        assert!(transcript.contains("[2/3] structure:branch"));
        assert!(transcript.contains("[3/3] objective:root"));
        assert!(transcript.contains("the branch claim"));
        assert!(transcript.contains("supporters:"));
        assert!(transcript.contains("decisions recorded: 3; targets remaining: 0"));
        assert_eq!(record_lines(dir.path()).len(), 3);
    }

    #[test]
    fn a_target_shows_each_comment_above_its_anchor_and_the_deadline() {
        // Arrange: a comment on every anchor a structure and a bind carry.
        let dir = project_with(
            "\
// a file comment, shown nowhere

objective root {
  ```
  the root claim
  ```
  supporters: branch
}

// shared with the thermal argument
structure branch {
  ```
  the branch claim
  ```
  // one entry per hazard
  supporters:
    // the only hazard so far
    leaf
  // revisit at CDR
  //
  // once the model lands
  until: M0
}

fiat leaf {
  ```
  checked in CI
  ```
  until: M0
  promote: bind // once the rig exists
}
",
        );
        phases(dir.path(), &["M0"], "M0");

        // Act: walk past every target.
        let transcript = run_interactive(dir.path(), "s\ns\ns\nq\n");

        // Assert
        assert!(
            transcript.contains(
                "\
  // shared with the thermal argument
  ╔══════════════════╗
  ║ the branch claim ║
  ╚══════════════════╝
  // one entry per hazard
  supporters:
  └─ // the only hazard so far
     ╭─ leaf ── blamed ─────────────────────────╮
     │ checked in CI                            │
     ├──────────────────────────────────────────┤
     │ no acceptance covers the current content │
     ╰──────────────────────────────────────────╯
  // revisit at CDR
  //
  // once the model lands
  until: M0
"
            ),
            "{transcript}"
        );
        assert!(
            transcript.contains("  until: M0\n  // once the rig exists\n  promote: bind\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("file comment"), "{transcript}");
    }

    #[test]
    fn an_evidence_reference_is_spelled_with_its_own_scheme_under_its_comment() {
        // Arrange: a veriq bind is never queued, so the target is rendered
        // directly.
        let node = ViewNode {
            id: "checked".to_owned(),
            mode: Mode::Bind,
            namespace: "arg".to_owned(),
            file: String::new(),
            description: "checked by a solver".to_owned(),
            tags: Vec::new(),
            evidence: Some(Evidence {
                kind: EvidenceKind::Veriq,
                target: "aocs.check".to_owned(),
            }),
            deadline: None,
            children: Vec::new(),
            defeaters: Vec::new(),
            side: None,
            comments: NodeComments {
                properties: BTreeMap::from([(Property::Veriq, "the shipped check".to_owned())]),
                ..NodeComments::default()
            },
            references: Vec::new(),
        };
        let item = QueueItem {
            id: node.id.clone(),
            mode: node.mode,
            current_hash: LocalView::fiat("unused", None).view_hash(),
            state: QueueState::NotAccepted,
            without_evidence: None,
        };
        let view = ArgumentView {
            nodes: vec![node.clone()],
            edges: Vec::new(),
            roots: Vec::new(),
            declared_at: std::collections::BTreeMap::new(),
            items: Vec::new(),
        };
        let mut out = Vec::new();

        // Act
        write_target(&node, &item, 1, 1, &view, &Statuses::new(), PLAIN, &mut out)
            .expect("writing to a vec succeeds");

        // Assert
        let text = String::from_utf8(out).expect("UTF-8");
        assert!(
            text.ends_with(
                "  ║ checked by a solver ║\n  ╚═════════════════════╝\n  \
                 // the shipped check\n  veriq: \"aocs.check\"\n\n"
            ),
            "{text}"
        );
    }

    /// A structure with one supporter and one commented defeater.
    fn view_with_a_defeater() -> ArgumentView {
        let node = |id: &str, mode: Mode, description: &str| ViewNode {
            id: id.to_owned(),
            mode,
            namespace: "arg".to_owned(),
            file: String::new(),
            description: description.to_owned(),
            tags: Vec::new(),
            evidence: None,
            deadline: None,
            children: Vec::new(),
            defeaters: Vec::new(),
            side: None,
            comments: NodeComments::default(),
            references: Vec::new(),
        };
        let mut claim = node("claim", Mode::Structure, "power holds");
        claim.children = vec!["leaf".to_owned()];
        claim.defeaters = vec![inka_core::view::ListedDefeater {
            id: "doubt".to_owned(),
            comment: Some("raised at the review".to_owned()),
        }];
        claim.comments.properties =
            BTreeMap::from([(Property::Defeaters, "what argues against it".to_owned())]);
        ArgumentView {
            nodes: vec![
                claim,
                node("doubt", Mode::Fiat, "the eclipse is too long"),
                node("leaf", Mode::Fiat, "taken as given"),
            ],
            edges: Vec::new(),
            roots: Vec::new(),
            declared_at: std::collections::BTreeMap::new(),
            items: Vec::new(),
        }
    }

    /// Writes `node`, the target at `position` of `total`, with the header
    /// its queue state gives it.
    #[allow(clippy::too_many_arguments)]
    fn write_target(
        node: &ViewNode,
        item: &QueueItem,
        position: usize,
        total: usize,
        view: &ArgumentView,
        statuses: &Statuses<'_>,
        screen: Screen,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let group = Group::of(&item.state);
        let heading = Heading {
            side: node.side,
            state: group.name(),
            group,
            detail: state_detail(&item.state, screen),
            rules_not_met: Vec::new(),
            without_evidence: None,
        };
        let content = LocalContent::of(view, &inka_core::evidence::EvidenceSet::default(), node);
        write_shown(
            node,
            &heading,
            (position, total),
            &content,
            statuses,
            screen,
            out,
        )
    }

    fn written(view: &ArgumentView) -> String {
        let node = &view.nodes[0];
        let item = QueueItem {
            id: node.id.clone(),
            mode: node.mode,
            current_hash: LocalView::fiat("unused", None).view_hash(),
            state: QueueState::NotAccepted,
            without_evidence: None,
        };
        let mut out = Vec::new();
        write_target(node, &item, 1, 1, view, &Statuses::new(), PLAIN, &mut out)
            .expect("writing to a vec succeeds");
        String::from_utf8(out).expect("UTF-8")
    }

    #[test]
    fn a_target_shows_its_defeaters_after_its_supporters() {
        // Arrange & Act
        let text = written(&view_with_a_defeater());

        // Assert: the supporters, then the comment on the property, the
        // property, and the entry under its own comment with its text.
        let supporters = text.find("  supporters:\n").expect(&text);
        let defeaters = text
            .find("  // what argues against it\n  defeaters:\n")
            .expect(&text);
        assert!(supporters < defeaters, "{text}");
        let listed = &text[defeaters..];
        assert!(listed.contains("// raised at the review"), "{text}");
        assert!(listed.contains("doubt"), "{text}");
        assert!(listed.contains("the eclipse is too long"), "{text}");
    }

    #[test]
    fn a_target_header_names_the_state_and_fills_the_terminal_width() {
        // Arrange: accept everything, then edit the leaf.
        let dir = scenario_project();
        run_interactive(dir.path(), "a\na\na\n");
        let argument = dir.path().join("argument/arg.inka");
        let text = fs::read_to_string(&argument).expect("the argument reads");
        fs::write(&argument, text.replace("taken as given", "taken, edited"))
            .expect("the argument writes");

        // Act
        let transcript = run_interactive(dir.path(), "s\ns\n");

        // Assert: every header is exactly as wide as the screen, and a target
        // changed since it was accepted says who accepted the earlier version
        // under it.
        let headers: Vec<&str> = transcript
            .lines()
            .filter(|line| line.starts_with("── ["))
            .collect();
        assert_eq!(headers.len(), 2, "{transcript}");
        for header in &headers {
            assert_eq!(measure_text_width(header), PLAIN.width, "{header}");
        }
        assert!(
            transcript.contains(
                "── [1/2] fiat:leaf ── pro ── changed since accepted ────────\n   \
                 ? alice in inka review accepted an earlier version\n\n  \
                 ╔═══════════════╗\n  ║ taken, edited ║\n  ╚═══════════════╝\n"
            ),
            "{transcript}"
        );
    }

    #[test]
    fn a_header_wider_than_the_terminal_gets_no_rule_to_wrap() {
        // Arrange: a screen narrower than the header itself.
        let node = ViewNode {
            id: "leaf".to_owned(),
            mode: Mode::Fiat,
            namespace: "arg".to_owned(),
            file: String::new(),
            description: "taken as given".to_owned(),
            tags: Vec::new(),
            evidence: None,
            deadline: None,
            children: Vec::new(),
            defeaters: Vec::new(),
            side: None,
            comments: NodeComments::default(),
            references: Vec::new(),
        };
        let item = QueueItem {
            id: node.id.clone(),
            mode: node.mode,
            current_hash: LocalView::fiat("unused", None).view_hash(),
            state: QueueState::NotAccepted,
            without_evidence: None,
        };
        let view = ArgumentView {
            nodes: vec![node.clone()],
            edges: Vec::new(),
            roots: Vec::new(),
            declared_at: std::collections::BTreeMap::new(),
            items: Vec::new(),
        };
        let narrow = Screen {
            color: false,
            width: 10,
        };
        let mut out = Vec::new();

        // Act
        write_target(
            &node,
            &item,
            1,
            1,
            &view,
            &Statuses::new(),
            narrow,
            &mut out,
        )
        .expect("writing to a vec succeeds");
        let text = String::from_utf8(out).expect("UTF-8");

        // Assert
        assert!(
            text.starts_with("\n── [1/1] fiat:leaf ── not accepted \n"),
            "{text:?}"
        );
    }

    #[test]
    fn colour_marks_the_state_and_leaves_the_text_unchanged() {
        // Arrange
        let dir = scenario_project();
        let render = |color: bool| {
            let request = Request {
                approver: "alice".to_owned(),
                device: None,
                choice: QueueChoice::default(),
                verbose: false,
                action: Action::Interactive { all: false },
            };
            let mut input = Cursor::new(b"a\nq\n".to_vec());
            let mut now = || -> Timestamp {
                "2026-11-01T00:00:00Z"
                    .parse()
                    .expect("the fixed instant parses")
            };
            let session = Session {
                input: &mut input,
                input_is_tty: true,
                now: &mut now,
                screen: Screen { color, ..PLAIN },
            };
            let mut out = Vec::new();
            run(
                dir.path(),
                &request,
                session,
                &mut out,
                &mut Vec::new(),
                false,
            )
            .expect("writing to vecs succeeds");
            String::from_utf8(out).expect("the transcript is UTF-8")
        };

        // Act: the same session twice, the records of the first removed.
        let coloured = render(true);
        fs::remove_dir_all(dir.path().join("records")).expect("the records remove");
        let plain = render(false);

        // Assert: yellow for the not accepted target, green for the accept,
        // cyan for a property key — and nothing but styling differs from the
        // plain rendering.
        assert!(
            coloured.contains("\u{1b}[33mnot accepted\u{1b}[0m"),
            "{coloured:?}"
        );
        assert!(
            coloured.contains("\u{1b}[32mrecorded accept\u{1b}[0m"),
            "{coloured:?}"
        );
        assert!(
            coloured.contains("\u{1b}[36msupporters:\u{1b}[0m"),
            "{coloured:?}"
        );
        assert!(
            coloured.contains("\u{1b}[34m\u{1b}[1mleaf\u{1b}[0m"),
            "{coloured:?}"
        );
        assert!(
            coloured.contains("\u{1b}[33m\u{1b}[1m╔════════════════╗\u{1b}[0m"),
            "{coloured:?}"
        );
        assert!(!plain.contains('\u{1b}'), "{plain:?}");
        assert_eq!(console::strip_ansi_codes(&coloured), plain);
    }

    #[test]
    fn descriptions_wrap_to_the_terminal_and_children_hang_from_guides() {
        // Arrange: descriptions longer than the 60-column screen, one of
        // them Japanese, which has no spaces to break at.
        let dir = project_with(
            "objective root {\n  ```\n  the root claim is long enough that it cannot fit on \
             one line of a sixty column terminal\n  ```\n  supporters: first, second\n}\n\n\
             fiat first {\n  ```\n  the first child also says rather more than a single \
             line of the terminal can hold\n  ```\n}\n\n\
             fiat second {\n  ```\n  評価はコミット済みの入力だけから再現でき、\
             途中で環境の状態を一切読まないことを前提とする。\n  ```\n}\n",
        );

        // Act
        let transcript = run_interactive(dir.path(), "s\ns\ns\n");

        // Assert: the frame closes on every line, the guides run down to the
        // last child, and nothing is wider than the screen.
        assert!(
            transcript.contains(
                "\
  ╔═════════════════════════════════════════════════════╗
  ║ the root claim is long enough that it cannot fit on ║
  ║ one line of a sixty column terminal                 ║
  ╚═════════════════════════════════════════════════════╝
  supporters:
  ├─ ╭─ first ── blamed ───────────────────────────────────╮
  │  │ the first child also says rather more than a single │
  │  │ line of the terminal can hold                       │
  │  ├─────────────────────────────────────────────────────┤
  │  │ no acceptance covers the current content            │
  │  ╰─────────────────────────────────────────────────────╯
  └─ ╭─ second ── blamed ─────────────────────────────────╮
     │ 評価はコミット済みの入力だけから再現でき、途中で環 │
     │ 境の状態を一切読まないことを前提とする。           │
     ├────────────────────────────────────────────────────┤
     │ no acceptance covers the current content           │
     ╰────────────────────────────────────────────────────╯
"
            ),
            "{transcript}"
        );
        for line in transcript.lines().filter(|line| line.starts_with("  ")) {
            assert!(measure_text_width(line) <= PLAIN.width, "{line}");
            assert_eq!(line.trim_end(), line, "no trailing blanks: {line:?}");
        }
    }

    #[test]
    fn a_child_frame_names_its_status_and_every_reason_it_is_blamed() {
        // Arrange: a root over children that fail in every way there is,
        // three of them blocked and so never offered as targets themselves.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/unestablished");

        // Act: skip every target and the hold; nothing is written to the
        // fixture.
        let transcript = run_interactive(&dir, "s\ns\ns\ns\ns\ns\ns\ns\ns\n");

        // Assert: the status follows the id in the top edge and the reasons
        // stand under a rule, in the words of `inka eval`.
        let root = transcript
            .split("objective:root")
            .nth(1)
            .unwrap_or_else(|| panic!("the root is the last target:\n{transcript}"));
        assert!(
            root.contains(
                "\
  ├─ ╭─ tested ── blamed ─────────────────────────╮
  │  │ checked in CI                              │
  │  ├────────────────────────────────────────────┤
  │  │ no imported test evidence provides `tests/ │
  │  │ hash_props.rs`                             │
  │  ╰────────────────────────────────────────────╯
"
            ),
            "{transcript}"
        );
        assert!(
            root.contains(
                "\
  ├─ ╭─ partial ── blamed ──────────────────────────────╮
  │  │ every platform is exercised                      │
  │  ├──────────────────────────────────────────────────┤
  │  │ - no acceptance covers the current content       │
  │  │ - required executions were skipped, cancelled or │
  │  │   missing: macos, windows                        │
  │  ╰──────────────────────────────────────────────────╯
"
            ),
            "{transcript}"
        );
        assert!(
            root.contains("on hold by ? sato on the command line, placed"),
            "{transcript}"
        );
        for line in root.lines().filter(|line| line.starts_with("  ")) {
            assert!(measure_text_width(line) <= PLAIN.width, "{line}");
        }
    }

    #[test]
    fn a_child_accepted_in_the_session_reads_as_established_under_its_parent() {
        // Arrange
        let dir = scenario_project();

        // Act: accept the leaf, then look at its parent.
        let transcript = run_interactive(dir.path(), "a\ns\ns\n");

        // Assert: an established child gets its status and no foot.
        assert!(
            transcript.contains(
                "\
  supporters:
  └─ ╭─ leaf ── established ─╮
     │ taken as given        │
     ╰───────────────────────╯
"
            ),
            "{transcript}"
        );
    }

    #[test]
    fn a_child_failing_only_through_what_is_below_it_says_how_many_are_blamed() {
        // Arrange
        let dir = scenario_project();

        // Act: leave the leaf, accept the branch, then look at the root.
        let transcript = run_interactive(dir.path(), "s\na\ns\n");

        // Assert: the branch has no cause of its own, so it is not blamed;
        // which node below it is, its own local view says.
        assert!(
            transcript.contains(
                "\
  supporters:
  └─ ╭─ branch ── not established ─╮
     │ the branch claim            │
     ├─────────────────────────────┤
     │ 1 node below it is blamed   │
     ╰─────────────────────────────╯
"
            ),
            "{transcript}"
        );
    }

    #[test]
    fn colour_repeats_a_child_status_and_never_carries_it_alone() {
        // Arrange
        let dir = scenario_project();
        let request = Request {
            approver: "alice".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Interactive { all: false },
        };
        let mut input = Cursor::new(b"a\ns\ns\n".to_vec());
        let mut now = || -> Timestamp {
            "2026-11-01T00:00:00Z"
                .parse()
                .expect("the fixed instant parses")
        };
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: Screen {
                color: true,
                width: 60,
            },
        };
        let mut out = Vec::new();

        // Act
        run(
            dir.path(),
            &request,
            session,
            &mut out,
            &mut Vec::new(),
            false,
        )
        .expect("writing to vecs succeeds");
        let coloured = String::from_utf8(out).expect("UTF-8");

        // Assert: green for established, red for blamed, the word in both.
        assert!(
            coloured.contains("\u{1b}[32mestablished\u{1b}[0m"),
            "{coloured:?}"
        );
        assert!(
            coloured.contains("\u{1b}[31mblamed\u{1b}[0m"),
            "{coloured:?}"
        );
    }

    #[test]
    fn source_text_reaches_the_terminal_with_its_escapes_and_bidi_controls_as_code_points() {
        // Arrange: an escape sequence and a right-to-left override in a
        // comment, a line of nothing but control characters, and a tab.
        let dir = project_with(
            "objective root {\n  ```\n  the root claim\n  ```\n  supporters: leaf\n}\n\n\
             fiat leaf {\n  ```\n  taken\tas given\n  ```\n  \
             // red \u{1b}[31malert\u{202E} reversed\n  // \u{1b}\u{7}\n  until: M0\n}\n",
        );
        phases(dir.path(), &["M0"], "M0");

        // Act
        let transcript = run_interactive(dir.path(), "s\ns\nq\n");
        let (_, styled, _) = session_on(STYLED, "alice", dir.path(), false, "s\ns\nq\n");

        // Assert: none reaches the terminal, and none is dropped.
        assert!(!transcript.contains('\u{1b}'), "{transcript:?}");
        assert!(!transcript.contains('\u{202E}'), "{transcript:?}");
        assert!(
            transcript.contains(
                "  // red <U+001B>[31malert<U+202E> reversed\n  // <U+001B><U+0007>\n  until: M0\n"
            ),
            "{transcript:?}"
        );
        assert!(
            transcript.contains("  ║ taken    as given ║\n"),
            "{transcript:?}"
        );
        // Styled, each is in reverse video inside the dimmed comment, which
        // stays dimmed to its end.
        assert!(
            styled.contains(
                "\u{1b}[2m// red \u{1b}[7m<U+001B>\u{1b}[27m[31malert\u{1b}[7m<U+202E>\u{1b}[27m \
                 reversed\u{1b}[0m\n"
            ),
            "{styled:?}"
        );
        assert!(!carries_a_control(&styled, true), "{styled:?}");
    }

    #[test]
    fn the_test_id_of_a_bind_without_evidence_reaches_the_terminal_without_escapes() {
        // Arrange: a test id with an escape sequence and a right-to-left
        // override, as the source may carry it.
        let target = "t::\u{1b}[31mred\u{202E}::x".to_owned();

        // Act: both ways a bind is without its evidence.
        let lacks = blocked_line(
            &BlockedReason::MissingEvidence {
                target: target.clone(),
            },
            PLAIN,
        );
        let none = blocked_line(&BlockedReason::NoEvidenceConfigured { target }, PLAIN);

        // Assert: the words differ, and each control is its code point.
        assert_eq!(
            lacks,
            "no imported test evidence provides `t::<U+001B>[31mred<U+202E>::x`"
        );
        assert_eq!(
            none,
            "the project imports no test evidence: nothing provides \
             `t::<U+001B>[31mred<U+202E>::x`"
        );
    }

    /// The list says who made each judgement, and where, in the words the
    /// Web UI is tested on for the same judges (`web/fixtures/wording.json`).
    #[test]
    fn the_list_words_who_and_where_as_the_web_ui_does() {
        // Arrange
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/fixtures/wording.json");
        let wording: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("the fixture reads"))
                .expect("the fixture is JSON");
        let by: Vec<Judge> = wording["judges"]
            .as_array()
            .expect("judges")
            .iter()
            .map(|case| serde_json::from_value(case["judge"].clone()).expect("a judge"))
            .collect();
        let review = &wording["review"];

        // Act & Assert
        assert_eq!(
            state_detail(&QueueState::ChangedSinceAccepted { by: by.clone() }, PLAIN).as_deref(),
            review["changed_since_accepted"].as_str()
        );
        assert_eq!(
            state_detail(&QueueState::AcceptedByOthers { by: by.clone() }, PLAIN).as_deref(),
            review["accepted_by_others"].as_str()
        );
        assert_eq!(
            state_detail(
                &QueueState::OnHold {
                    by: by.clone(),
                    undecided: true
                },
                PLAIN
            )
            .as_deref(),
            review["on_hold"].as_str()
        );
        assert_eq!(held_line(&by, PLAIN).as_deref(), review["held_by"].as_str());
    }

    /// A screen with styling, as a terminal has it.
    const STYLED: Screen = Screen {
        color: true,
        width: 60,
    };

    /// What `action` prints for alice on `screen`.
    fn printed_on(screen: Screen, action: Action, dir: &Path, answers: &str) -> String {
        let request = Request {
            approver: "alice".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action,
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(dir, &request, session, &mut out, &mut err, false).expect("writing to vecs succeeds");
        String::from_utf8(out).expect("UTF-8")
    }

    /// Whether `text` carries a control character other than a line feed
    /// and a tab, or a bidirectional control: what must not reach a
    /// terminal. With `styled`, the sequences that style the output are
    /// taken out first.
    fn carries_a_control(text: &str, styled: bool) -> bool {
        let text = if styled {
            console::strip_ansi_codes(text).into_owned()
        } else {
            text.to_owned()
        };
        text.chars()
            .any(|character| character != '\n' && stand_in::is_stood_in(character))
    }

    #[test]
    fn a_character_the_terminal_must_not_get_is_drawn_as_its_code_point() {
        assert_eq!(PLAIN.shown("a\u{1b}[31mb\tc"), "a<U+001B>[31mb\tc");
        assert_eq!(
            PLAIN.shown("\u{2066}x\u{2069}\u{202A}y\u{202E}"),
            "<U+2066>x<U+2069><U+202A>y<U+202E>"
        );
        // A zero-width joiner builds emoji; it is not a bidi control.
        assert_eq!(
            PLAIN.shown("\u{1F469}\u{200D}\u{1F4BB}"),
            "\u{1F469}\u{200D}\u{1F4BB}"
        );
    }

    #[test]
    fn a_stand_in_is_in_reverse_video_when_the_output_is_styled() {
        assert_eq!(
            STYLED.shown("a\u{202E}b\u{1b}"),
            "a\u{1b}[7m<U+202E>\u{1b}[27mb\u{1b}[7m<U+001B>\u{1b}[27m"
        );
    }

    #[test]
    fn the_style_around_a_stand_in_carries_on_after_it() {
        // Arrange & Act: an id in its blue, with an escape in the middle.
        let id = STYLED.id().apply_to(STYLED.shown("a\u{1b}b")).to_string();

        // Assert: reverse video is switched off by itself, and the blue is
        // reset only at the end.
        assert_eq!(
            id,
            "\u{1b}[34m\u{1b}[1ma\u{1b}[7m<U+001B>\u{1b}[27mb\u{1b}[0m"
        );
    }

    #[test]
    fn a_stand_in_takes_the_width_of_its_code_point_when_a_frame_is_measured() {
        assert_eq!(measure_text_width(&STYLED.shown("a\u{202E}b")), 10);
        assert_eq!(measure_text_width(&PLAIN.shown("a\u{202E}b")), 10);
    }

    #[test]
    fn a_code_point_typed_in_a_text_is_not_in_reverse_video_as_a_stand_in_is() {
        assert_eq!(STYLED.shown("typed <U+202E>"), "typed <U+202E>");
        assert_ne!(
            STYLED.shown("typed <U+202E>"),
            STYLED.shown("typed \u{202E}")
        );
    }

    #[test]
    fn two_texts_that_differ_only_in_such_a_character_are_shown_differently() {
        for screen in [PLAIN, STYLED] {
            assert_ne!(screen.shown("accept\u{202E}"), screen.shown("accept"));
            assert_ne!(
                screen.shown("accept\u{202E}"),
                screen.shown("accept\u{202D}")
            );
            assert_ne!(screen.shown("a\u{1b}b"), screen.shown("ab"));
        }
    }

    #[test]
    fn a_stand_in_the_wrap_breaks_keeps_its_reverse_video_on_each_line_and_off_the_frame() {
        // Arrange: twenty columns end where the stand-in begins, inside it
        // at each of its characters, and where it ends.
        for before in 12..=20 {
            let text = format!("{}\u{202E}{}", "x".repeat(before), "y".repeat(15));

            // Act
            let wrapped = wrap(&text, 20, STYLED);
            let framed = frame(&wrapped, None, &[], Frame::Child, STYLED);

            // Assert: the text is wrapped as it is without styling.
            let plain = wrap(&text, 20, PLAIN);
            let stripped: Vec<String> = wrapped
                .iter()
                .map(|line| console::strip_ansi_codes(line).into_owned())
                .collect();
            assert_eq!(stripped, plain);
            assert_eq!(
                plain.concat(),
                format!("{}<U+202E>{}", "x".repeat(before), "y".repeat(15))
            );
            // Every character of the stand-in is in reverse video and
            // nothing else is: on each line, framed or not, what is
            // reversed is a piece of the stand-in that ends on that line,
            // and the pieces make it whole.
            for lines in [&wrapped, &framed] {
                let mut reversed = String::new();
                for line in lines {
                    let mut rest = line.as_str();
                    while let Some(on) = rest.find(REVERSE_ON) {
                        assert!(!rest[..on].contains(REVERSE_OFF), "{line:?}");
                        let after = &rest[on + REVERSE_ON.len()..];
                        let off = after
                            .find(REVERSE_OFF)
                            .unwrap_or_else(|| panic!("reverse video ends on its line: {line:?}"));
                        assert!(off > 0, "{line:?}");
                        assert!(!after[..off].contains('\u{1b}'), "{line:?}");
                        reversed.push_str(&after[..off]);
                        rest = &after[off + REVERSE_OFF.len()..];
                    }
                    assert!(!rest.contains(REVERSE_OFF), "{line:?}");
                }
                assert_eq!(reversed, "<U+202E>", "{lines:?}");
            }
            // The frame is as wide as without styling.
            let widths: Vec<usize> = framed.iter().map(|line| measure_text_width(line)).collect();
            assert!(widths.iter().all(|width| *width == widths[0]), "{framed:?}");
        }
    }

    #[test]
    fn a_line_feed_in_what_is_shown_on_one_line_is_drawn_as_its_code_point() {
        assert_eq!(PLAIN.shown("one\ntwo"), "one<U+000A>two");
        assert_ne!(PLAIN.shown("one\ntwo"), PLAIN.shown("onetwo"));
    }

    #[test]
    fn a_text_of_several_lines_ends_its_lines_at_line_feeds_only() {
        assert_eq!(lines("a\nb\n").collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(lines("a\r\nb\rc").collect::<Vec<_>>(), ["a\r", "b\rc"]);
        assert_eq!(lines("a\n\nb").collect::<Vec<_>>(), ["a", "", "b"]);
        assert_eq!(lines("").count(), 0);
        assert_eq!(
            wrap("a\r\nb", 40, PLAIN),
            ["a<U+000D>".to_owned(), "b".to_owned()]
        );
    }

    /// A project whose bind names a test with an override in its id, whose
    /// imported body carries an escape, a lone carriage return and a line
    /// that ends in CRLF, and whose leaf has an override in its description.
    fn project_with_controls() -> tempfile::TempDir {
        let dir = project_with(
            "objective root {\n    ```\n    it is tested\n    ```\n    supporters: tested, leaf\n}\n\n\
             bind tested {\n    ```\n    the margin holds\n    ```\n    // the rig test\n    \
             test: \"margin::\u{202E}holds\"\n}\n\n\
             fiat leaf {\n    ```\n    taken \u{202E}as given\n    ```\n}\n",
        );
        let manifest = dir.path().join("inka.toml");
        let text = fs::read_to_string(&manifest).expect("the manifest reads");
        fs::write(
            &manifest,
            format!("{text}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("evidence.json"),
            "{\"v\": 1, \"tests\": [{\"id\": \"margin::\u{202E}holds\", \"body\": \"fn holds() \
             {\\r\\n    clear(\\\"\\u001b[2J\\\");\\rlone\\n}\", \"executions\": [{\"case\": \
             \"default\", \"outcome\": \"pass\"}]}]}",
        )
        .expect("the evidence writes");
        dir
    }

    #[test]
    fn the_walk_draws_the_stand_ins_of_a_description_a_test_id_and_a_contract_body() {
        // Arrange
        let dir = project_with_controls();

        // Act
        let transcript = printed_on(
            PLAIN,
            Action::Interactive { all: false },
            dir.path(),
            "s\ns\ns\n",
        );

        // Assert: the id, the body — whose line ending in CRLF ends as any
        // other, and whose lone carriage return is drawn — the description,
        // and the description again where the root lists the leaf.
        assert!(!carries_a_control(&transcript, false), "{transcript:?}");
        assert!(
            transcript.contains(
                "  test: \"margin::<U+202E>holds\"\n    \
                 ╭─ body ────────────────────────────────╮\n    \
                 │ fn holds() {                          │\n    \
                 │     clear(\"<U+001B>[2J\");<U+000D>lone │\n    \
                 │ }                                     │\n    \
                 ╰───────────────────────────────────────╯\n"
            ),
            "{transcript}"
        );
        assert!(
            transcript.contains("  ║ taken <U+202E>as given ║\n"),
            "{transcript}"
        );
        assert!(
            transcript.contains("     │ taken <U+202E>as given "),
            "{transcript}"
        );
    }

    #[test]
    fn styled_output_draws_the_stand_ins_in_reverse_video_and_sends_no_control_of_the_text() {
        // Arrange
        let dir = project_with_controls();

        // Act
        let transcript = printed_on(
            STYLED,
            Action::Interactive { all: false },
            dir.path(),
            "s\ns\ns\n",
        );

        // Assert: every escape left is one that styles, and the frames are
        // as wide as the stand-ins make them.
        assert!(!carries_a_control(&transcript, true), "{transcript:?}");
        assert!(
            transcript.contains("\"margin::\u{1b}[7m<U+202E>\u{1b}[27mholds\"\n"),
            "{transcript:?}"
        );
        assert!(
            transcript.contains(
                "clear(\"\u{1b}[7m<U+001B>\u{1b}[27m[2J\");\u{1b}[7m<U+000D>\u{1b}[27mlone "
            ),
            "{transcript:?}"
        );
        assert!(
            transcript.contains(" taken \u{1b}[7m<U+202E>\u{1b}[27mas given "),
            "{transcript:?}"
        );
        assert_eq!(
            console::strip_ansi_codes(&transcript),
            printed_on(
                PLAIN,
                Action::Interactive { all: false },
                dir.path(),
                "s\ns\ns\n"
            )
        );
    }

    #[test]
    fn a_hold_shows_the_stand_ins_of_its_comment_in_the_list_and_in_the_walk() {
        // Arrange: a hold whose comment carries an override; a record takes
        // no other control character.
        let dir = project_with_controls();
        let (outcome, _, err) = run_single(
            "alice",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("why \u{202E}not".to_owned()),
            },
        );
        assert!(matches!(outcome, Outcome::Ok), "{err}");

        // Act
        let list = printed_on(PLAIN, Action::List, dir.path(), "");
        let styled = printed_on(STYLED, Action::List, dir.path(), "");
        let walk = printed_on(
            PLAIN,
            Action::Interactive { all: true },
            dir.path(),
            &"s\n".repeat(6),
        );

        // Assert: under the holds in force, with the judgement of the
        // reviewer, with the hold and the text it was placed on, and under
        // the node that lists the held one.
        assert!(
            list.contains(" on fiat:leaf: why <U+202E>not (in force on leaf)\n"),
            "{list}"
        );
        assert!(
            styled
                .contains(" on fiat:leaf: why \u{1b}[7m<U+202E>\u{1b}[27mnot (in force on leaf)\n"),
            "{styled:?}"
        );
        assert!(
            walk.contains("  your judgement: hold: why <U+202E>not\n"),
            "{walk}"
        );
        assert!(
            walk.contains(
                " on fiat:leaf: why <U+202E>not\n    the text it was placed on:\n    \
                 ╭────────────────────────╮\n    \
                 │ taken <U+202E>as given │\n    \
                 ╰────────────────────────╯\n"
            ),
            "{walk}"
        );
        assert!(walk.contains("fiat:leaf: why <U+202E>not "), "{walk}");
        for printed in [&list, &walk] {
            assert!(!carries_a_control(printed, false), "{printed:?}");
        }
        assert!(!carries_a_control(&styled, true), "{styled:?}");
    }

    #[test]
    fn one_decision_draws_the_stand_ins_of_what_it_was_given_when_it_refuses_it() {
        // Arrange & Act: a name of a hold that is none, with an escape.
        let dir = project_with_controls();
        let (outcome, _, err) = run_single(
            "alice",
            dir.path(),
            Decision::Release {
                hold: "nothing\u{1b}[2J\u{202E}".to_owned(),
                comment: Some("no longer".to_owned()),
            },
        );

        // Assert
        assert!(matches!(outcome, Outcome::Failed), "{err}");
        assert!(
            err.contains("`nothing<U+001B>[2J<U+202E>` does not name a hold"),
            "{err:?}"
        );
        assert!(!carries_a_control(&err, false), "{err:?}");
    }

    #[test]
    fn what_changed_since_an_acceptance_shows_a_character_that_is_not_drawn_as_written() {
        // Arrange: alice accepts the leaf; its description then gains an
        // override and nothing else.
        let argument = |leaf: &str| {
            format!(
                "objective root {{\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}}\n\n\
                 fiat leaf {{\n    ```\n    {leaf}\n    ```\n}}\n"
            )
        };
        let dir = project_with(&argument("taken as given"));
        walked("alice", dir.path(), "a\nq\n");
        fs::write(
            dir.path().join("argument/arg.inka"),
            argument("taken as\u{202E} given"),
        )
        .expect("the argument writes");

        // Act
        let plain = walked("alice", dir.path(), "q\n");
        let (_, styled, _) = session_on(STYLED, "alice", dir.path(), false, "q\n");

        // Assert: the two texts differ only in the override, the acceptance
        // of one does not cover the other, and the difference shows why.
        assert!(
            plain.contains("fiat:leaf ── pro ── changed since accepted ─"),
            "{plain}"
        );
        assert!(plain.contains("- taken as given\n"), "{plain}");
        assert!(plain.contains("+ taken as<U+202E> given\n"), "{plain}");
        assert!(
            styled.contains("taken as\u{1b}[7m<U+202E>\u{1b}[27m given"),
            "{styled:?}"
        );
        assert!(!carries_a_control(&plain, false), "{plain:?}");
        assert!(!carries_a_control(&styled, true), "{styled:?}");
    }

    #[test]
    fn an_unrecognized_answer_reprompts_and_skip_moves_on() {
        // Arrange & Act
        let dir = scenario_project();
        let transcript = run_interactive(dir.path(), "x\ns\nq\n");

        // Assert
        assert!(transcript.contains("please answer a, h, b, d, s or q"));
        assert!(transcript.contains("decisions recorded: 0; targets remaining: 3"));
        assert_eq!(record_lines(dir.path()).len(), 0);
    }

    #[test]
    fn invalid_utf8_input_reprompts_instead_of_aborting() {
        // Arrange & Act: a stray byte, then a skip and a quit.
        let dir = scenario_project();
        let (outcome, transcript) = run_interactive_bytes(dir.path(), b"\xff\xfe\ns\nq\n");

        // Assert: the session survives the byte and records nothing.
        assert!(matches!(outcome, Outcome::Ok));
        assert!(transcript.contains("please answer a, h, b, d, s or q"));
        assert_eq!(record_lines(dir.path()).len(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_store_failure_fails_the_command_instead_of_exiting_zero() {
        use std::os::unix::fs::PermissionsExt;

        // Arrange: an records directory nothing can write into.
        let dir = scenario_project();
        let records = dir.path().join("records");
        fs::create_dir(&records).expect("the records directory creates");
        fs::set_permissions(&records, fs::Permissions::from_mode(0o555))
            .expect("the permissions set");

        // Act: the reviewer accepts, the store refuses.
        let (outcome, transcript) = run_interactive_bytes(dir.path(), b"a\nq\n");

        // Assert: the decision that was not kept must not exit zero.
        fs::set_permissions(&records, fs::Permissions::from_mode(0o755))
            .expect("the permissions restore");
        assert!(
            matches!(outcome, Outcome::Failed),
            "transcript:\n{transcript}"
        );
        assert!(transcript.contains("decisions recorded: 0"));
    }

    #[test]
    fn the_end_of_input_quits_the_loop() {
        // Arrange & Act: the terminal closed mid-queue.
        let dir = scenario_project();
        let transcript = run_interactive(dir.path(), "a\n");

        // Assert: one decision stands; nothing was invented for the rest.
        assert!(transcript.contains("decisions recorded: 1; targets remaining: 2"));
        assert_eq!(record_lines(dir.path()).len(), 1);
    }

    // --- The walk -------------------------------------------------------

    /// A clock that never gives the same instant twice, in any session of
    /// the test run: two records that say the same thing are two records.
    fn tick() -> Timestamp {
        static SECONDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let seconds = SECONDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!(
            "2026-11-01T{:02}:{:02}:{:02}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
        .parse()
        .expect("an instant")
    }

    /// Runs an interactive session of `approver` over `dir`, with `--all`
    /// when `all`, and returns the outcome, what was printed and what was
    /// reported.
    fn session(approver: &str, dir: &Path, all: bool, answers: &str) -> (Outcome, String, String) {
        session_on(PLAIN, approver, dir, all, answers)
    }

    /// As [`session`], on `screen`.
    fn session_on(
        screen: Screen,
        approver: &str,
        dir: &Path,
        all: bool,
        answers: &str,
    ) -> (Outcome, String, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Interactive { all },
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        )
    }

    /// carol's device, with a certificate of the test issuer valid at any
    /// time.
    fn carol_s_device() -> Device {
        let key = inka_core::identity::test_issuer::device_key(8);
        let certificate = inka_core::identity::test_issuer::Grant {
            reviewer: "carol",
            provider: inka_core::identity::Provider::GitHub,
            account: "1003",
            display_name: "Carol",
            valid_after: 0,
            valid_before: u64::MAX,
        }
        .issue(
            key.public_key(),
            &inka_core::identity::test_issuer::current(),
        );
        Device::new(key, certificate, Issuers::shipped(), 0).expect("the device signs")
    }

    /// What `inka review --list` prints for carol over `dir`, signing with
    /// `device` when one is given.
    fn listed_as(dir: &Path, device: Option<Device>) -> String {
        let request = Request {
            approver: "carol".to_owned(),
            device,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::List,
        };
        let mut input = Cursor::new(Vec::new());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: false,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        let (out, err) = (
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        );
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        out
    }

    /// An interactive session of carol over `dir` that signs with her
    /// device and must end well; returns what it printed.
    fn walked_signed(dir: &Path, answers: &str) -> String {
        let request = Request {
            approver: "carol".to_owned(),
            device: Some(carol_s_device()),
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Interactive { all: false },
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        let (out, err) = (
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        );
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert!(!err.contains("error"), "{out}{err}");
        out
    }

    #[test]
    fn a_signed_session_signs_what_it_registers_and_decides_and_reads_it_as_its_own() {
        // Arrange: a defeater no record registers.
        let dir = project_with(ARGUED);

        // Act: carol's signed session registers the defeater, accepts the
        // leaf, and leaves.
        let transcript = walked_signed(dir.path(), "a\nq\n");

        // Assert: both records are hers, signed, and verify.
        assert!(
            transcript.starts_with(
                "registered fiat:doubt from source: recorded a hold on it in records/carol.jsonl\n"
            ),
            "{transcript}"
        );
        assert!(
            transcript.contains("recorded accept of fiat:leaf\n"),
            "{transcript}"
        );
        let text = fs::read_to_string(dir.path().join("records/carol.jsonl"))
            .expect("carol's records are written");
        let labels: Vec<_> = text
            .lines()
            .map(|line| {
                let record = serde_json::from_str::<inka_core::record::node::Record>(line)
                    .expect("the line reads")
                    .verified(Issuers::shipped())
                    .expect("the line verifies");
                let signer = record.signer().expect("the record is signed");
                assert!(signer.same_reviewer(carol_s_device().signer()));
                record.label()
            })
            .collect();
        assert_eq!(
            labels,
            [
                inka_core::record::node::Label::Hold,
                inka_core::record::node::Label::Accept
            ]
        );

        // Act & Assert: the list of her signed session has the leaf no
        // longer needing review; the list of an unsigned session under her
        // name has it as accepted by others, since a signed record is not
        // its own.
        let list = listed_as(dir.path(), Some(carol_s_device()));
        assert!(!list.contains("fiat:leaf"), "{list}");
        assert!(!list.contains("Accepted by others"), "{list}");
        let unsigned = listed_as(dir.path(), None);
        assert!(unsigned.contains("Accepted by others (1)\n"), "{unsigned}");

        // Act & Assert: a session started again reads the acceptance as hers,
        // not as one of others, and writes nothing more.
        let again = walked_signed(dir.path(), "q\n");
        assert!(!again.contains("fiat:leaf"), "{again}");
        assert!(!again.contains("accepted by others"), "{again}");
        assert_eq!(
            fs::read_to_string(dir.path().join("records/carol.jsonl"))
                .expect("carol's records")
                .lines()
                .count(),
            2
        );
    }

    /// A session that must end well; returns what it printed.
    fn walked(approver: &str, dir: &Path, answers: &str) -> String {
        let (outcome, transcript, err) = session(approver, dir, false, answers);
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        // Nothing that is an error is reported.
        assert!(!err.contains("error"), "{transcript}{err}");
        transcript
    }

    /// The labels of the records of `approver`, in the order written.
    fn labels_of(dir: &Path, approver: &str) -> Vec<String> {
        records_of(dir, approver)
            .iter()
            .map(|record| record["label"].as_str().expect("a label").to_owned())
            .collect()
    }

    /// The identifier of the first hold the page gives on the node `id`.
    fn hold_on(dir: &Path, id: &str) -> String {
        let inka_core::wire::Page::Argument(page) =
            inka_core::wire::page(dir, None, inka_core::identity::Issuers::shipped())
        else {
            panic!("the project presents");
        };
        page.nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.holds.first())
            .unwrap_or_else(|| panic!("a hold is in force on `{id}`"))
            .id
            .clone()
    }

    const CLAIM: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
                         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";

    const ARGUED: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
                          fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
                          fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n";

    #[test]
    fn a_session_whose_registration_hold_a_hold_rule_leaves_out_writes_none_and_says_why() {
        // Arrange: a project whose policy keeps only signed
        // holds on `doubt`.
        let dir = project_with(ARGUED);
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"review-scenario\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { M0 }\ncurrent M0\n\nhold doubt {\n    only: signed\n}\n",
        )
        .expect("the policy writes");

        // Act: alice, unsigned, starts a session and leaves.
        let (_, transcript) = run_interactive_as("alice", dir.path(), b"q\n");

        // Assert: no hold is written, and the session says why.
        assert!(
            transcript.starts_with(
                "did not register fiat:doubt from source: a hold of this session would be left \
                 out by the rule `hold doubt` (only: signed) of the policy, and would register \
                 nothing; a session whose hold the rule keeps registers it\n"
            ),
            "{transcript}"
        );
        assert!(record_lines(dir.path()).is_empty(), "{transcript}");
    }

    /// What `inka check` says of `dir`, and whether it passes.
    fn checked(dir: &Path) -> (bool, String) {
        let mut out = Vec::new();
        let outcome =
            crate::check::run(dir, false, &mut out, false).expect("writing to a vec succeeds");
        (
            matches!(outcome, Outcome::Ok),
            String::from_utf8(out).expect("UTF-8"),
        )
    }

    /// Every file of the record store of `dir`, with its content, sorted.
    fn store_of(dir: &Path) -> Vec<(String, String)> {
        let mut files: Vec<(String, String)> = fs::read_dir(dir.join("records"))
            .map(|entries| {
                entries
                    .map(|entry| entry.expect("an entry").path())
                    .filter(|path| path.is_file())
                    .map(|path| {
                        (
                            path.file_name()
                                .expect("a name")
                                .to_string_lossy()
                                .into_owned(),
                            fs::read_to_string(&path).expect("the file reads"),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
    }

    const LEAF_PROMPT: &str =
        "[a]ccept  place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit > ";
    const HOLD_PROMPT: &str = "re[l]ease hold  a[b]stain  [t]urn into defeater  [s]kip  [q]uit > ";
    /// [`LEAF_PROMPT`] in a project with phases, where an accept can be
    /// given until one of them.
    const LEAF_PROMPT_WITH_PHASES: &str = "[a]ccept  accept [u]ntil a phase  place [h]old  a[b]stain  raise [d]efeater  [s]kip  \
                                           [q]uit > ";

    #[test]
    fn a_defeater_of_the_source_is_registered_when_a_session_starts_and_only_then() {
        // Arrange: a defeater written by hand, and no record.
        let dir = project_with(ARGUED);
        let unregistered = "defeater `doubt` is not registered: no hold names it; start `inka \
                            review` to register it";

        // Assert: the check fails and names it.
        let (passes, said) = checked(dir.path());
        assert!(!passes, "{said}");
        assert!(said.contains(unregistered), "{said}");

        // Act & Assert: the list and a decision given on the command line
        // register nothing.
        let list = Request {
            approver: "alice".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::List,
        };
        let single = Request {
            approver: "alice".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Single {
                decision: Decision::Accept {
                    target: "leaf".to_owned(),
                    comment: None,
                    until: None,
                },
            },
        };
        for request in [&list, &single] {
            let mut input = Cursor::new(Vec::new());
            let mut now = tick;
            let session = Session {
                input: &mut input,
                input_is_tty: true,
                now: &mut now,
                screen: PLAIN,
            };
            let (mut out, mut err) = (Vec::new(), Vec::new());
            run(dir.path(), request, session, &mut out, &mut err, false).expect("it runs");
        }
        assert_eq!(labels_of(dir.path(), "alice"), ["accept"]);
        assert!(!checked(dir.path()).0);

        // Act: a session starts, and is left at once.
        let transcript = walked("bob", dir.path(), "q\n");

        // Assert: exactly one hold, on the defeater, with the fixed comment
        // and under the approver of the session; and the check passes.
        assert!(
            transcript.starts_with(
                "registered fiat:doubt from source: recorded a hold on it in records/bob.jsonl\n"
            ),
            "{transcript}"
        );
        let written = records_of(dir.path(), "bob");
        assert_eq!(written.len(), 1, "{written:?}");
        assert_eq!(written[0]["label"], "hold");
        assert_eq!(written[0]["target"], "fiat:doubt");
        assert_eq!(written[0]["comment"], "registered from source");
        assert_eq!(written[0]["frontend"], "review");
        let (passes, said) = checked(dir.path());
        assert!(passes, "{said}");

        // Act & Assert: a session started again, by anyone, writes nothing
        // more.
        let before = store_of(dir.path());
        for approver in ["bob", "carol"] {
            let transcript = walked(approver, dir.path(), "q\n");
            assert!(!transcript.contains("registered"), "{transcript}");
        }
        assert_eq!(store_of(dir.path()), before);
    }

    #[test]
    fn a_renamed_defeater_keeps_its_registration_also_when_its_hold_was_released() {
        // Arrange: the defeater is registered, and its hold released.
        let dir = project_with(ARGUED);
        walked("bob", dir.path(), "q\n");
        let hold = hold_on(dir.path(), "doubt");
        record_from_elsewhere(
            dir.path(),
            "carol",
            inka_core::recording::Operation::Release {
                hold: hold.parse().expect("an identifier"),
                comment: Some("argued elsewhere".to_owned()),
            },
            "2026-11-03T00:00:00Z",
        );

        // Act: it is renamed, its text left alone.
        fs::write(
            dir.path().join("argument/arg.inka"),
            ARGUED.replace("doubt", "objection"),
        )
        .expect("the argument writes");

        // Assert: the check passes, and a session writes no new hold.
        let (passes, said) = checked(dir.path());
        assert!(passes, "{said}");
        let before = store_of(dir.path());
        let transcript = walked("dave", dir.path(), "q\n");
        assert!(!transcript.contains("registered"), "{transcript}");
        assert_eq!(store_of(dir.path()), before);

        // A defeater whose id and text have both changed is a new one.
        fs::write(
            dir.path().join("argument/arg.inka"),
            ARGUED
                .replace("doubt", "objection")
                .replace("the claim is too strong", "the claim is far too strong"),
        )
        .expect("the argument writes");
        assert!(!checked(dir.path()).0);
        let transcript = walked("dave", dir.path(), "q\n");
        assert!(
            transcript.contains("registered fiat:objection from source"),
            "{transcript}"
        );
    }

    #[test]
    fn one_target_goes_through_its_five_steps_in_order() {
        // Arrange: bob holds the leaf.
        let dir = project_with(CLAIM);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let hold = hold_on(dir.path(), "leaf");

        // Act: alice accepts the leaf, is shown the hold, and releases it;
        // then she leaves.
        let transcript = walked("alice", dir.path(), "a\nl\nit is given\nq\n");

        // Assert: the local view and the judgement; then the hold, with who
        // placed it, why, and the text as it was; then the release; then
        // the accept, which waited for it.
        let order = [
            "── [1/2] fiat:leaf ── pro ── on hold ─",
            LEAF_PROMPT,
            &format!("  hold {hold} by ? bob in inka review on fiat:leaf: not given at all\n"),
            "    the text it was placed on:\n",
            "│ taken as given │",
            HOLD_PROMPT,
            "comment (required) > ",
            &format!("recorded release of {hold} (on fiat:leaf)\n"),
            "recorded accept of fiat:leaf\n",
            "── [2/2] objective:root ── pro ── not accepted ─",
        ];
        let mut rest = transcript.as_str();
        for step in order {
            let (_, after) = rest
                .split_once(step)
                .unwrap_or_else(|| panic!("`{step}` comes next in:\n{transcript}"));
            rest = after;
        }
        assert_eq!(labels_of(dir.path(), "alice"), ["release", "accept"]);
        let written = records_of(dir.path(), "alice");
        assert_eq!(written[0]["comment"], "it is given");
        assert_eq!(written[0]["frontend"], "review");
        assert!(
            transcript.ends_with("decisions recorded: 2; targets remaining: 1\n"),
            "{transcript}"
        );
    }

    #[test]
    fn an_accept_chosen_while_a_hold_is_left_in_place_is_not_recorded_and_that_is_said() {
        // Arrange: bob and carol hold the leaf.
        let dir = project_with(CLAIM);
        for (approver, instant) in [
            ("bob", "2026-11-02T00:00:00Z"),
            ("carol", "2026-11-02T00:00:01Z"),
        ] {
            record_from_elsewhere(
                dir.path(),
                approver,
                inka_core::recording::Operation::Hold {
                    target: "leaf".to_owned(),
                    comment: Some("not given".to_owned()),
                },
                instant,
            );
        }

        // Act: alice accepts, releases bob's hold and skips carol's.
        let (outcome, transcript, err) =
            session("alice", dir.path(), false, "a\nl\nit is given\ns\nq\n");

        // Assert: no accept, which is said and is no failure.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(!err.contains("error"), "{err}");
        assert!(
            transcript.contains("no accept recorded: 1 hold remains on fiat:leaf\n"),
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["release"]);

        // With both left in place, both remain.
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("still not given".to_owned()),
            },
            "2026-11-02T00:00:02Z",
        );
        let (outcome, transcript, _) = session("dave", dir.path(), false, "a\ns\ns\nq\n");
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(
            transcript.contains("no accept recorded: 2 holds remain on fiat:leaf\n"),
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "dave"), Vec::<String>::new());
    }

    #[test]
    fn a_hold_or_an_abstain_is_recorded_before_the_holds_are_gone_through() {
        // Arrange: bob holds the leaf.
        let dir = project_with(CLAIM);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let hold = hold_on(dir.path(), "leaf");

        // Act: alice places a hold of her own, and abstains on bob's; carol
        // abstains on the node, and on bob's hold.
        let alice = walked("alice", dir.path(), "h\nnor to me\nb\nq\n");
        let carol = walked("carol", dir.path(), "b\nb\ns\nq\n");

        // Assert: the judgement is written first; the hold alice has just
        // placed is not one that was already there, and is not shown to
        // her.
        let recorded = alice
            .find("recorded hold of fiat:leaf\n")
            .expect("the hold");
        let shown = alice
            .find(&format!("  hold {hold} by ? bob in inka review"))
            .expect("bob's hold");
        assert!(recorded < shown, "{alice}");
        assert_eq!(alice.matches("\n  hold sha256:").count(), 1, "{alice}");
        assert_eq!(labels_of(dir.path(), "alice"), ["hold", "abstain"]);
        let written = records_of(dir.path(), "alice");
        assert_eq!(written[0]["comment"], "nor to me");
        assert_eq!(written[1]["re"], hold.as_str());
        assert!(carol.contains("recorded abstain of fiat:leaf\n"), "{carol}");
        assert_eq!(labels_of(dir.path(), "carol")[..2], ["abstain", "abstain"]);
    }

    #[test]
    fn a_hold_the_reviewer_abstained_on_is_not_asked_about_again_until_it_is_released() {
        // Arrange: bob holds the leaf, and alice abstains on the hold.
        let dir = project_with(CLAIM);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let first = walked("alice", dir.path(), "s\nb\nq\n");
        assert!(first.contains(HOLD_PROMPT), "{first}");

        // Act & Assert: the leaf is listed for her, and not walked.
        let again = walked("alice", dir.path(), "q\n");
        assert!(
            again.contains("On hold (1)\n  fiat:leaf  by ? bob in inka review"),
            "{again}"
        );
        assert!(!again.contains("fiat:leaf ── pro"), "{again}");
        assert!(!again.contains(HOLD_PROMPT), "{again}");

        // Nor after the text of the node changes: the leaf is walked, as
        // changed text is, and the hold is not shown.
        fs::write(
            dir.path().join("argument/arg.inka"),
            CLAIM.replace("taken as given", "taken as given, more or less"),
        )
        .expect("the argument writes");
        // With `--all` the edited leaf is shown; she gives no judgement,
        // and the walk goes on to the root without asking about the hold.
        let (outcome, changed, err) = session("alice", dir.path(), true, "s\ns\nq\n");
        assert!(matches!(outcome, Outcome::Ok), "{changed}{err}");
        let (_, leaf) = changed
            .split_once("] fiat:leaf ──")
            .unwrap_or_else(|| panic!("the edited leaf is shown in:\n{changed}"));
        assert!(leaf.contains("taken as given, more or less"), "{changed}");
        assert!(leaf.contains("] objective:root ──"), "{changed}");
        assert!(!changed.contains(HOLD_PROMPT), "{changed}");
        assert!(!changed.contains("\n  hold sha256:"), "{changed}");

        // Another reviewer is asked.
        let carol = walked("carol", dir.path(), "s\ns\nq\n");
        assert!(carol.contains(HOLD_PROMPT), "{carol}");
    }

    #[test]
    fn a_hold_without_a_target_comes_before_the_queue_with_its_three_operations() {
        // Arrange: bob holds `leaf`, which is then taken out of the
        // argument with everything that listed it.
        let dir = project_with(ARGUED);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let hold = hold_on(dir.path(), "leaf");
        fs::write(
            dir.path().join("argument/arg.inka"),
            "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n    defeaters: doubt\n}\n\n\
             fiat kept {\n    ```\n    something else\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n",
        )
        .expect("the argument writes");
        let prompt = "re[l]ease hold  r[e]attach hold  a[b]stain  [s]kip  [q]uit > ";

        // Act: alice abstains on it, and goes on to the queue.
        let alice = walked("alice", dir.path(), "b\ns\nq\n");

        // Assert: it is shown first, with who placed it, why and the text
        // as it was; after the abstain the queue follows.
        let (before, after) = alice.split_once(prompt).expect("the hold is asked about");
        assert!(before.contains("── Hold without a target ─"), "{alice}");
        assert!(
            before.contains(&format!(
                "{hold} by ? bob in inka review on fiat:leaf: not given at all"
            )),
            "{alice}"
        );
        assert!(before.contains("│ taken as given │"), "{alice}");
        assert!(!before.contains("[1/"), "{alice}");
        assert!(
            after.starts_with(&format!("recorded abstain of {hold} (on fiat:leaf)\n")),
            "{alice}"
        );
        assert!(
            after.contains("── [1/3] fiat:kept ── pro ── not accepted ─"),
            "{alice}"
        );
        // She is not asked about it again; it stays listed.
        let again = walked("alice", dir.path(), "q\n");
        assert!(!again.contains(prompt), "{again}");
        assert!(
            again.contains("Holds that fail the overall result (1)"),
            "{again}"
        );

        // Act: carol reattaches it. Only nodes of its side are offered, and
        // one of the other side is not taken.
        let carol = walked("carol", dir.path(), "e\ndoubt\nkept\n\nq\n");

        // Assert
        assert!(
            carol.contains("nodes of the pro side: kept, other\n"),
            "{carol}"
        );
        assert!(
            carol.contains("`doubt` is not a node of the pro side\n"),
            "{carol}"
        );
        assert!(carol.contains("recorded hold of fiat:kept\n"), "{carol}");
        assert!(
            carol.contains(&format!("recorded release of {hold} (on fiat:leaf)\n")),
            "{carol}"
        );
        assert_eq!(labels_of(dir.path(), "carol")[..2], ["hold", "release"]);

        // Act: dave releases the new one from the node it is on now.
        let dave = walked("dave", dir.path(), "s\nl\nit is given\nq\n");
        assert!(!dave.contains(prompt), "{dave}");
        assert!(dave.contains("recorded release of"), "{dave}");
    }

    #[test]
    fn a_reattachment_the_release_rules_never_count_is_refused_in_the_walk_and_writes_nothing() {
        // Arrange: only the holder releases. bob holds `leaf`, which is
        // then taken out of the argument with everything that listed it.
        let dir = project_with(CLAIM);
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"review-scenario\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { M0 }\ncurrent M0\n\nrelease * {\n    require: holder\n}\n",
        )
        .expect("the policy writes");
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let hold = hold_on(dir.path(), "leaf");
        fs::write(
            dir.path().join("argument/arg.inka"),
            "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
             fiat kept {\n    ```\n    something else\n    ```\n}\n",
        )
        .expect("the argument writes");
        let before = store_of(dir.path());

        // Act: carol, who did not place it, reattaches it to `kept`.
        let (outcome, transcript, err) = session("carol", dir.path(), false, "e\nkept\n\nq\n");

        // Assert: the session says which rule refuses it and why, fails,
        // and writes neither the new hold nor the release.
        let said = format!("{transcript}{err}");
        assert!(matches!(outcome, Outcome::Failed), "{said}");
        assert!(
            said.contains(&format!(
                "the hold {hold} is not reattached by `carol`: reattaching releases it, and \
                 the rule `release *` (no predicate of `holder` counts this reviewer) of the \
                 policy would never count that release, whoever else releases the hold"
            )),
            "{said}"
        );
        assert!(said.contains("decisions recorded: 0;"), "{said}");
        assert_eq!(store_of(dir.path()), before, "{said}");

        // Act: bob, who placed it, reattaches it.
        let bob = walked("bob", dir.path(), "e\nkept\n\nq\n");

        // Assert
        assert!(bob.contains("recorded hold of fiat:kept\n"), "{bob}");
        assert!(
            bob.contains(&format!("recorded release of {hold} (on fiat:leaf)\n")),
            "{bob}"
        );
    }

    #[test]
    fn the_words_offered_follow_the_side_of_the_node_and_what_it_lists() {
        // Arrange: a counterclaim that lists nothing, one that lists an
        // answer, and one that is a bind.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters:\n        bare,\n        answered,\n        tested\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat bare {\n    ```\n    too strong\n    ```\n}\n\n\
             fiat answered {\n    ```\n    too wide\n    ```\n    defeaters: answer\n}\n\n\
             fiat answer {\n    ```\n    as wide as the evidence\n    ```\n}\n\n\
             bind tested {\n    ```\n    it fails in the cold\n    ```\n    test: \"cold::fails\"\n}\n",
        );
        fs::write(
            dir.path().join("evidence.json"),
            r#"{"v": 1, "tests": [{"id": "cold::fails", "body": "fn fails() {}", "executions": [{"case": "default", "outcome": "pass"}]}]}"#,
        )
        .expect("the evidence writes");
        let manifest = dir.path().join("inka.toml");
        let text = fs::read_to_string(&manifest).expect("the manifest reads");
        fs::write(
            &manifest,
            format!("{text}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
        )
        .expect("the manifest writes");

        // Act: every target is skipped, and so is every hold on it.
        let transcript = walked("alice", dir.path(), &"s\n".repeat(12));

        // Assert: each target under its side, with the words of its
        // situation.
        let offered = |id: &str| -> String {
            let (_, from) = transcript
                .split_once(&format!(":{id} ── "))
                .unwrap_or_else(|| panic!("`{id}` is walked in:\n{transcript}"));
            let line = from
                .lines()
                .find(|line| line.ends_with(" > ") || line.contains("[s]kip"))
                .expect("a prompt");
            format!("{} | {}", from.lines().next().expect("a header"), line)
        };
        let prompt = |id: &str| {
            let said = offered(id);
            let (header, prompt) = said.split_once(" | ").expect("two halves");
            (
                header.split(' ').next().expect("a side").to_owned(),
                prompt.split(" > ").next().expect("a prompt").to_owned(),
            )
        };
        let judged = "[c]hange decision  answer [d]efeater  [s]kip  [q]uit";
        // The session has registered the three counterclaims and the
        // answer under alice, so each reads as judged by her: the words of
        // the situation follow a change of decision.
        assert_eq!(
            prompt("root"),
            (
                "pro".to_owned(),
                "[a]ccept  place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit".to_owned()
            )
        );
        for id in ["bare", "answered", "tested"] {
            assert_eq!(prompt(id), ("con".to_owned(), judged.to_owned()), "{id}");
        }
        assert_eq!(
            prompt("answer"),
            (
                "pro".to_owned(),
                "[c]hange decision  raise [d]efeater  [s]kip  [q]uit".to_owned()
            )
        );

        // Act: bob, who has judged none of them, changes nothing and is
        // offered the words of each situation.
        let transcript = walked("bob", dir.path(), &"s\n".repeat(12));
        let words = |id: &str| -> String {
            let (_, from) = transcript
                .split_once(&format!(":{id} ── "))
                .unwrap_or_else(|| panic!("`{id}` is walked in:\n{transcript}"));
            from.lines()
                .find(|line| line.contains("[s]kip"))
                .expect("a prompt")
                .split(" > ")
                .next()
                .expect("a prompt")
                .to_owned()
        };
        assert_eq!(
            words("bare"),
            "place [h]old  a[b]stain  answer [d]efeater  [s]kip  [q]uit"
        );
        for id in ["answered", "tested"] {
            assert_eq!(
                words(id),
                "mark [r]esolved  [n]ot resolved  a[b]stain  answer [d]efeater  [s]kip  [q]uit",
                "{id}"
            );
        }
        assert_eq!(
            words("answer"),
            "[a]ccept  place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit"
        );
        // A key that is not on offer is not taken.
        let transcript = walked("carol", dir.path(), "r\nq\n");
        assert!(transcript.contains("please answer "), "{transcript}");
    }

    #[test]
    fn mark_resolved_and_not_resolved_record_a_resolved_and_a_hold() {
        // Arrange: a counterclaim with an answer; its registration is
        // released.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    too wide\n    ```\n    defeaters: answer\n}\n\n\
             fiat answer {\n    ```\n    as wide as the evidence\n    ```\n}\n",
        );
        walked("zoe", dir.path(), "q\n");
        for id in ["doubt", "answer"] {
            record_from_elsewhere(
                dir.path(),
                "zoe",
                inka_core::recording::Operation::Release {
                    hold: hold_on(dir.path(), id).parse().expect("an identifier"),
                    comment: Some("registered only".to_owned()),
                },
                if id == "doubt" {
                    "2026-11-03T00:00:00Z"
                } else {
                    "2026-11-03T00:00:01Z"
                },
            );
        }

        // Act: alice marks the counterclaim resolved; bob says it is not.
        let alice = walked("alice", dir.path(), "s\ns\nr\nq\n");
        let bob = walked("bob", dir.path(), "s\ns\nn\nthe answer misses it\nq\n");

        // Assert
        assert!(alice.contains("── con ── "), "{alice}");
        assert!(
            alice.contains("recorded resolved of fiat:doubt\n"),
            "{alice}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["resolved"]);
        assert!(bob.contains("recorded hold of fiat:doubt\n"), "{bob}");
        assert_eq!(labels_of(dir.path(), "bob"), ["hold"]);
        assert_eq!(
            records_of(dir.path(), "bob")[0]["comment"],
            "the answer misses it"
        );
    }

    #[test]
    fn the_header_names_the_side_with_and_without_colour() {
        let dir = project_with(ARGUED);
        let coloured = Screen {
            color: true,
            width: 60,
        };

        let (_, plain, _) = session("alice", dir.path(), false, "s\ns\ns\ns\n");
        let (_, colour, _) = session_on(coloured, "bob", dir.path(), false, "s\ns\ns\ns\n");

        // The word carries it; the colour only repeats it.
        assert!(
            plain.contains("fiat:leaf ── pro ── not accepted ─"),
            "{plain}"
        );
        assert!(plain.contains("fiat:doubt ── con ── on hold ─"), "{plain}");
        assert!(!plain.contains('\u{1b}'), "{plain}");
        assert!(colour.contains("\u{1b}[32mpro\u{1b}[0m"), "{colour:?}");
        assert!(colour.contains("\u{1b}[31mcon\u{1b}[0m"), "{colour:?}");
    }

    #[test]
    fn with_all_a_judged_target_is_walked_with_its_judgement_and_a_change_of_decision() {
        // Arrange: alice has accepted both targets.
        let dir = project_with(CLAIM);
        let first = walked("alice", dir.path(), "a\na\n");
        assert!(
            first.ends_with("decisions recorded: 2; targets remaining: 0\n"),
            "{first}"
        );

        // Act & Assert: nothing is left to walk without `--all`.
        assert_eq!(
            walked("alice", dir.path(), ""),
            "nothing needs a decision\n"
        );

        // Act: with it, she goes on from the leaf and changes her decision
        // on the root to a hold.
        let (outcome, transcript, err) = session(
            "alice",
            dir.path(),
            true,
            "s\nc\nh\nthe leaf does not carry it\n",
        );

        // Assert: both are shown, each with the judgement she has on it.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains("── [1/2] fiat:leaf ── pro ── established ─"),
            "{transcript}"
        );
        assert_eq!(
            transcript.matches("  your judgement: accept\n").count(),
            2,
            "{transcript}"
        );
        assert_eq!(
            transcript
                .matches("[c]hange decision  raise [d]efeater  [s]kip  [q]uit > ")
                .count(),
            2,
            "{transcript}"
        );
        assert!(
            transcript.contains("recorded hold of objective:root\n"),
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["accept", "accept", "hold"]);

        // A change of decision to an accept must say why, and is asked.
        let dir = project_with(CLAIM);
        walked("alice", dir.path(), "b\nq\n");
        let (_, transcript, _) =
            session("alice", dir.path(), true, "c\na\nI have read it now\nq\n");
        assert!(
            transcript.contains("  your judgement: abstain\n"),
            "{transcript}"
        );
        assert!(transcript.contains("comment (required) > "), "{transcript}");
        let written = records_of(dir.path(), "alice");
        assert_eq!(written[1]["label"], "accept");
        assert_eq!(written[1]["comment"], "I have read it now");
    }

    #[test]
    fn a_target_whose_items_changed_since_it_was_accepted_is_shown_with_the_items() {
        // Arrange: alice accepts the leaf, which refers to a term; the body
        // of the term then changes, and nothing of the leaf.
        let argument = |body: &str| {
            format!(
                "objective root {{\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}}\n\n\
                 fiat leaf {{\n    ```\n    each {{@rw}} keeps its margin\n    ```\n}}\n\n\
                 term rw {{\n    ```\n    {body}\n    ```\n    name: \"reaction wheel\"\n}}\n"
            )
        };
        let dir = project_with(&argument("A flywheel."));
        walked("alice", dir.path(), "a\nq\n");
        fs::write(
            dir.path().join("argument/arg.inka"),
            argument("A wheel that stores angular momentum."),
        )
        .expect("the argument writes");

        // Act
        let alice = walked("alice", dir.path(), "q\n");

        // Assert: the leaf is to be accepted again, and the difference says
        // that it is the item that changed.
        assert!(
            alice.contains("fiat:leaf ── pro ── changed since accepted ─"),
            "{alice}"
        );
        assert!(
            alice.contains(
                "  items:\n  └─ ╭─ term rw ── \"reaction wheel\" ─────────╮\n     \
                 │ A wheel that stores angular momentum. │\n     \
                 ╰───────────────────────────────────────╯\n"
            ),
            "{alice}"
        );
        assert!(
            alice.contains(
                "  changed since you accepted it:\n  items:\n    term \"reaction wheel\":\n      \
                 body:\n      - A flywheel.\n      + A wheel that stores angular momentum.\n\n"
            ),
            "{alice}"
        );
    }

    #[test]
    fn a_target_is_shown_with_every_item_it_reaches_and_a_figure_with_its_file() {
        // Arrange: the leaf refers to a term twice and to a figure; the
        // term refers to a table, which the leaf does not name. The root
        // refers to nothing.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    each {@rw} of {@layout} is a {@rw}\n    ```\n}\n\n\
             // As the supplier names it.\n\
             term rw #aocs {\n    ```\n    A flywheel.\n\n    Sized by the {@budget}, whose every line is long enough not to fit the width of the terminal.\n    ```\n    name: \"reaction wheel\"\n}\n\n\
             figure layout {\n    ```\n    The pyramid.\n    ```\n    name: \"Figure 1\"\n    file: \"figures/layout.svg\"\n}\n\n\
             table budget {\n    ```\n    | wheel | margin |\n    | 1     | 30 %   |\n    ```\n    name: \"momentum budget\"\n}\n",
        );
        let image =
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>";
        fs::create_dir(dir.path().join("figures")).expect("the directory creates");
        fs::write(dir.path().join("figures/layout.svg"), image).expect("the image writes");

        // Act: the leaf is shown first, then the root.
        let transcript = walked("alice", dir.path(), "s\nq\n");

        // Assert: under the local view of the leaf, each item once in the
        // order it is reached, its body in full and wrapped, the comment
        // above it; the figure with its file, its type and the digest of
        // its image, and that the image is not shown.
        let expected = "  items:\n  \
             ├─ // As the supplier names it.\n  \
             │  ╭─ term rw ── \"reaction wheel\" ─────────────────────╮\n  \
             │  │ A flywheel.                                       │\n  \
             │  │                                                   │\n  \
             │  │ Sized by the momentum budget, whose every line is │\n  \
             │  │ long enough not to fit the width of the terminal. │\n  \
             │  ╰───────────────────────────────────────────────────╯\n  \
             ├─ ╭─ table budget ── \"momentum budget\" ─╮\n  \
             │  │ | wheel | margin |                  │\n  \
             │  │ | 1     | 30 %   |                  │\n  \
             │  ╰─────────────────────────────────────╯\n  \
             └─ ╭─ figure layout ── \"Figure 1\" ───────────────────────╮\n     \
             │ The pyramid.                                        │\n     \
             ├─────────────────────────────────────────────────────┤\n     \
             │ file: figures/layout.svg (image/svg+xml)            │\n     \
             │ sha256:b131556c36b0323b4981999443b5b22f7e35032e604d │\n     \
             │ 152b2d6698fc072e88c1                                │\n     \
             │ the image is not shown in a terminal: open the file │\n     \
             │ to see what you judge                               │\n     \
             ╰─────────────────────────────────────────────────────╯\n";
        assert!(transcript.contains(expected), "{transcript}");
        // The root lists the leaf and refers to no item itself.
        assert_eq!(transcript.matches("  items:\n").count(), 1, "{transcript}");
    }

    /// One entry of a stored item table.
    fn stored_item(
        kind: inka_core::view::ItemKind,
        name: &str,
        body: &str,
        comment: Option<&str>,
        image: Option<&str>,
    ) -> inka_core::hash::StoredItem {
        inka_core::hash::StoredItem {
            kind,
            name: name.to_owned(),
            body: body.to_owned(),
            comment: comment.map(str::to_owned),
            image_hash: image.map(str::to_owned),
            references: Vec::new(),
        }
    }

    #[test]
    fn the_difference_of_the_items_says_which_item_changed_and_what_of_it() {
        use inka_core::view::ItemKind::{Figure, Table, Term};
        // Arrange: a term whose body and comment changed, a figure whose
        // image changed, a term under another name, a table that is gone
        // and a term that is new; one term stayed as it was.
        let before = [
            stored_item(Term, "wheel", "one\ntwo", Some("old note"), None),
            stored_item(Figure, "Figure 1", "The layout.", None, Some("sha256:aa")),
            stored_item(Term, "bus", "The bus.", None, None),
            stored_item(Table, "budget", "| a |", None, None),
            stored_item(Term, "kept", "As it was.", None, None),
        ];
        let now = [
            stored_item(Term, "wheel", "one\n2", None, None),
            stored_item(Figure, "Figure 1", "The layout.", None, Some("sha256:bb")),
            stored_item(Term, "power bus", "The bus.", None, None),
            stored_item(Term, "kept", "As it was.", None, None),
            stored_item(Term, "spare", "A spare.", None, None),
        ];
        let changed = inka_core::wire::ItemsChange::between(&before, &[0], &now, &[0])
            .expect("the tables differ");

        // Act
        let lines = walk::items_difference(&changed);

        // Assert
        assert_eq!(
            lines,
            [
                "  term \"wheel\":",
                "    body:",
                "      one",
                "    - two",
                "    + 2",
                "    comment:",
                "    - old note",
                "  figure \"Figure 1\":",
                "    image: was sha256:aa, is now sha256:bb",
                "  term \"power bus\", named \"bus\" before:",
                "- table \"budget\"",
                "+ term \"spare\"",
            ]
        );
    }

    #[test]
    fn an_item_added_before_one_that_changed_is_not_taken_for_it() {
        use inka_core::view::ItemKind::Term;
        // Arrange: `spare` is new and stands first; `wheel` reads
        // otherwise; `budget` is as it was.
        let before = [
            stored_item(Term, "wheel", "A wheel.", None, None),
            stored_item(Term, "budget", "The budget.", None, None),
        ];
        let now = [
            stored_item(Term, "spare", "A spare.", None, None),
            stored_item(Term, "wheel", "A flywheel.", None, None),
            stored_item(Term, "budget", "The budget.", None, None),
        ];
        let changed = inka_core::wire::ItemsChange::between(&before, &[0, 1], &now, &[0, 1, 2])
            .expect("the tables differ");

        // Act
        let lines = walk::items_difference(&changed);

        // Assert: the two bodies of `wheel` are compared, and `spare` is new.
        assert_eq!(
            lines,
            [
                "  term \"wheel\":",
                "    body:",
                "    - A wheel.",
                "    + A flywheel.",
                "+ term \"spare\"",
            ]
        );
    }

    #[test]
    fn an_item_removed_before_one_that_changed_is_not_taken_for_it() {
        use inka_core::view::ItemKind::Term;
        // Arrange: the mirror: `spare` stood first and is gone.
        let before = [
            stored_item(Term, "spare", "A spare.", None, None),
            stored_item(Term, "wheel", "A wheel.", None, None),
        ];
        let now = [stored_item(Term, "wheel", "A flywheel.", None, None)];
        let changed = inka_core::wire::ItemsChange::between(&before, &[0, 1], &now, &[0])
            .expect("the tables differ");

        // Act
        let lines = walk::items_difference(&changed);

        // Assert
        assert_eq!(
            lines,
            [
                "  term \"wheel\":",
                "    body:",
                "    - A wheel.",
                "    + A flywheel.",
                "- term \"spare\"",
            ]
        );
    }

    #[test]
    fn an_item_under_another_name_is_still_found_by_its_place_among_what_is_left() {
        use inka_core::view::ItemKind::{Table, Term};
        // Arrange: the term at the second place has another name and
        // another body; the items around it changed their bodies and kept
        // their names.
        let before = [
            stored_item(Term, "wheel", "A wheel.", None, None),
            stored_item(Term, "bus", "The bus.", None, None),
            stored_item(Table, "budget", "| a |", None, None),
        ];
        let now = [
            stored_item(Term, "wheel", "A flywheel.", None, None),
            stored_item(Term, "power bus", "The power bus.", None, None),
            stored_item(Table, "budget", "| a | b |", None, None),
        ];
        let changed = inka_core::wire::ItemsChange::between(&before, &[0], &now, &[0])
            .expect("the tables differ");

        // Act
        let lines = walk::items_difference(&changed);

        // Assert
        assert_eq!(
            lines,
            [
                "  term \"wheel\":",
                "    body:",
                "    - A wheel.",
                "    + A flywheel.",
                "  term \"power bus\", named \"bus\" before:",
                "    body:",
                "    - The bus.",
                "    + The power bus.",
                "  table \"budget\":",
                "    body:",
                "    - | a |",
                "    + | a | b |",
            ]
        );
    }

    #[test]
    fn the_difference_of_the_items_says_when_only_the_references_changed() {
        // Arrange
        let table = [stored_item(
            inka_core::view::ItemKind::Term,
            "wheel",
            "A wheel.",
            None,
            None,
        )];
        let changed = inka_core::wire::ItemsChange::between(&table, &[0], &table, &[0, 0])
            .expect("the references differ");

        // Act
        let lines = walk::items_difference(&changed);

        // Assert
        assert_eq!(lines, ["  the references to them changed"]);
    }

    #[test]
    fn a_target_accepted_in_an_earlier_version_is_shown_with_what_changed() {
        // Arrange: alice accepts the leaf; its description then changes.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    first line\n    second line\n    third line\n    ```\n}\n",
        );
        walked("alice", dir.path(), "a\nq\n");
        fs::write(
            dir.path().join("argument/arg.inka"),
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    first line\n    another second line\n    third line\n    a fourth\n    ```\n}\n",
        )
        .expect("the argument writes");

        // Act
        let alice = walked("alice", dir.path(), "q\n");
        let bob = walked("bob", dir.path(), "q\n");

        // Assert: line by line, under the local view, for her and not for
        // one who accepted nothing.
        assert!(
            alice.contains("fiat:leaf ── pro ── changed since accepted ─"),
            "{alice}"
        );
        // The list names the state as the walk does.
        let (_, list) = tagged_as(Action::List, "alice", dir.path(), &[], "");
        assert!(list.contains("Changed since accepted (1)\n"), "{list}");
        assert!(!list.contains("Stale"), "{list}");
        assert!(
            alice.contains(
                "  changed since you accepted it:\n  description:\n    first line\n  - second \
                 line\n  + another second line\n    third line\n  + a fourth\n\n"
            ),
            "{alice}"
        );
        assert!(!bob.contains("changed since you accepted it"), "{bob}");
    }

    #[test]
    fn a_record_written_elsewhere_while_a_target_is_on_screen_shows_it_again() {
        // Arrange: while alice has the leaf on screen, its text is edited.
        let dir = project_with(CLAIM);
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(
                    dir.path().join("argument/arg.inka"),
                    CLAIM.replace("taken as given", "taken as given, more or less"),
                )
                .expect("the argument writes");
            }
            tick()
        };

        // Act: she accepts what was shown; shown the leaf again, she
        // accepts that.
        let (outcome, transcript, err) = run_session("alice", dir.path(), b"a\na\nq\n", &mut now);

        // Assert: nothing is recorded on text she was not shown, and that
        // is no failure.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains(
                "the project has changed since this was shown: showing it again as it reads now\n"
            ),
            "{transcript}"
        );
        assert_eq!(
            transcript.matches("[1/2] fiat:leaf").count(),
            2,
            "{transcript}"
        );
        assert!(
            transcript.contains("taken as given, more or less"),
            "{transcript}"
        );
        let written = records_of(dir.path(), "alice");
        assert_eq!(written.len(), 1);
    }

    /// What a session of `approver` says has changed on the target `id`
    /// since they accepted it: the lines under the heading, without their
    /// indent.
    fn changed_on(approver: &str, dir: &Path, id: &str) -> Vec<String> {
        let (_, transcript, _) = session(approver, dir, false, &"s\n".repeat(12));
        let (_, from) = transcript
            .split_once(&format!(":{id} ── "))
            .unwrap_or_else(|| panic!("`{id}` is walked in:\n{transcript}"));
        let (_, from) = from
            .split_once("  changed since you accepted it:\n")
            .unwrap_or_else(|| panic!("`{id}` is shown with what changed in:\n{transcript}"));
        from.lines()
            .take_while(|line| !line.is_empty())
            .map(|line| line.strip_prefix("  ").unwrap_or(line).to_owned())
            .collect()
    }

    #[test]
    fn the_contract_body_of_a_test_bind_is_shown_in_full_under_its_reference() {
        // Arrange: a bind whose imported test has a blank line, indentation
        // and a tab.
        let dir = project_with(
            "objective root {\n    ```\n    it is tested\n    ```\n    supporters: tested\n}\n\n\
             bind tested {\n    ```\n    the margin holds\n    ```\n    // the rig test\n    test: \"margin::holds\"\n}\n",
        );
        let manifest = dir.path().join("inka.toml");
        let text = fs::read_to_string(&manifest).expect("the manifest reads");
        fs::write(
            &manifest,
            format!("{text}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("evidence.json"),
            r##"{"v": 1, "tests": [{"id": "margin::holds", "body": "#[test]\nfn holds() {\n\n    let margin = 3;\n\tassert!(margin > 0);\n}", "executions": [{"case": "default", "outcome": "pass"}]}]}"##,
        )
        .expect("the evidence writes");

        // Act
        let (_, transcript, _) = session("alice", dir.path(), false, "s\ns\n");

        // Assert: under the reference, line by line, nothing folded.
        assert!(
            transcript.contains(
                "  // the rig test\n  test: \"margin::holds\"\n    \
                 ╭─ body ───────────────────╮\n    \
                 │ #[test]                  │\n    \
                 │ fn holds() {             │\n    \
                 │                          │\n    \
                 │     let margin = 3;      │\n    \
                 │     assert!(margin > 0); │\n    \
                 │ }                        │\n    \
                 ╰──────────────────────────╯\n"
            ),
            "{transcript}"
        );
    }

    #[test]
    fn a_test_bind_without_its_evidence_shows_its_reference_and_no_body() {
        // Arrange: the project imports no evidence.
        let dir = project_with(
            "objective root {\n    ```\n    it is tested\n    ```\n    supporters: tested\n}\n\n\
             bind tested {\n    ```\n    the margin holds\n    ```\n    test: \"margin::holds\"\n}\n",
        );

        // Act
        let (_, transcript, _) = session("alice", dir.path(), true, &"s\n".repeat(4));

        // Assert
        assert!(
            transcript.contains("  test: \"margin::holds\"\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("─ body ─"), "{transcript}");
    }

    #[test]
    fn what_changed_since_an_acceptance_is_shown_item_by_item() {
        // Arrange: alice accepts every target; then each item the view hash
        // covers changes on one of them.
        let before = "// why the root is claimed\n\
             objective root {\n    ```\n    the root claim\n    ```\n    \
             // the grounds\n    supporters:\n        // the main one\n        leaf,\n        twin\n}\n\n\
             fiat leaf {\n    ```\n    the leaf is given\n    ```\n    until: M0\n}\n\n\
             fiat twin {\n    ```\n    the twin is given\n    it has two lines\n    ```\n}\n\n\
             fiat extra {\n    ```\n    the extra is given\n    ```\n}\n\n\
             objective tests {\n    ```\n    it is tested\n    ```\n    supporters:\n        tested,\n        extra\n}\n\n\
             bind tested {\n    ```\n    the margin holds\n    ```\n    test: \"margin::holds\"\n}\n";
        let dir = project_with(before);
        let manifest = dir.path().join("inka.toml");
        let text = fs::read_to_string(&manifest).expect("the manifest reads");
        fs::write(
            &manifest,
            format!("{text}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
        )
        .expect("the manifest writes");
        let evidence = |body: &str| {
            fs::write(
                dir.path().join("evidence.json"),
                format!(
                    r#"{{"v": 1, "tests": [{{"id": "margin::holds", "body": "{body}", "executions": [{{"case": "default", "outcome": "pass"}}]}}]}}"#
                ),
            )
            .expect("the evidence writes");
        };
        evidence("fn holds() {}");
        phases(dir.path(), &["M0", "M1"], "M0");
        let (_, first, _) = session("alice", dir.path(), false, &"a\n".repeat(10));
        assert!(
            first.contains("recorded accept of objective:root"),
            "{first}"
        );
        assert!(first.contains("recorded accept of bind:tested"), "{first}");

        // Act: the root loses a supporter and gains one, its comments
        // change, and a defeater is added; the leaf's deadline changes; the
        // evidence of the bind changes.
        let after = before
            .replace(
                "// why the root is claimed",
                "// why the root is claimed at all",
            )
            .replace("// the grounds\n", "")
            .replace(
                "        // the main one\n        leaf,\n        twin\n",
                "        // still the main one\n        leaf,\n        extra\n",
            )
            .replace(
                "        extra\n}\n\nfiat leaf",
                "        extra\n    defeaters:\n        // new\n        other_doubt\n}\n\nfiat leaf",
            )
            .replace("    until: M0\n", "    until: M1\n    promote: bind\n")
            + "\nfiat other_doubt {\n    ```\n    nothing shows the root\n    ```\n}\n";
        fs::write(dir.path().join("argument/arg.inka"), after).expect("the argument writes");
        evidence("fn holds() { assert!(true) }");

        // Assert: each item under its own label, with what was there and
        // what is there now; an item that did not change is not named.
        let root = changed_on("alice", dir.path(), "root");
        assert_eq!(
            root,
            [
                "comment on the block:",
                "- why the root is claimed",
                "+ why the root is claimed at all",
                "comment on `supporters:`:",
                "- the grounds",
                "supporters:",
                "- \"the leaf is given\" (comment: the main one)",
                "- \"the twin is given…\"",
                "+ fiat:leaf \"the leaf is given\" (comment: still the main one)",
                "+ fiat:extra \"the extra is given\"",
                "defeaters:",
                "+ fiat:other_doubt \"nothing shows the root\" (comment: new)",
            ],
            "{root:#?}"
        );
        assert_eq!(
            changed_on("alice", dir.path(), "leaf"),
            ["until: was M0, is now M1", "promote: was none, is now bind"]
        );
        let tested = changed_on("alice", dir.path(), "tested");
        assert_eq!(tested.len(), 1, "{tested:#?}");
        let (was, now) = tested[0]
            .strip_prefix("interface hash: was ")
            .expect("the label")
            .split_once(", is now ")
            .expect("two hashes");
        // Both as they are printed, so that the same hash twice is seen.
        assert!(was.starts_with("sha256:") && now.starts_with("sha256:"));
        assert_ne!(was, now);
        // A deadline that is taken away, and a description beside it.
        let gone = fs::read_to_string(dir.path().join("argument/arg.inka"))
            .expect("the argument reads")
            .replace("    until: M1\n    promote: bind\n", "")
            .replace("the leaf is given\n", "the leaf is given, more or less\n");
        fs::write(dir.path().join("argument/arg.inka"), gone).expect("the argument writes");
        assert_eq!(
            changed_on("alice", dir.path(), "leaf"),
            [
                "description:",
                "- the leaf is given",
                "+ the leaf is given, more or less",
                "until: was M0, is now none",
            ]
        );
    }

    // --- Raise defeater, Answer defeater, Turn into defeater ----------------

    /// Whether the argument files of `dir` are in the canonical layout.
    fn formatted(dir: &Path) -> bool {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome =
            crate::fmt::run(dir, true, &mut out, &mut err, false).expect("writing to vecs");
        matches!(outcome, Outcome::Ok)
    }

    /// The hash the page gives the local view of the node `id`.
    fn hash_on_page(dir: &Path, id: &str) -> String {
        let inka_core::wire::Page::Argument(page) =
            inka_core::wire::page(dir, None, inka_core::identity::Issuers::shipped())
        else {
            panic!("the project presents");
        };
        page.nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.view_hash)
            .unwrap_or_else(|| panic!("`{id}` has a hash"))
            .to_string()
    }

    #[test]
    fn a_defeater_raised_on_a_target_shows_it_again_and_the_judgement_names_that_view() {
        // Arrange
        let dir = project_with(CLAIM);
        let before = hash_on_page(dir.path(), "leaf");

        // Act: alice raises a defeater on the leaf; shown the leaf again,
        // she accepts it.
        let transcript = walked(
            "alice",
            dir.path(),
            "d\nleaf_is_assumed\nnothing shows\nthat it is given\n\n\na\nq\n",
        );

        // Assert: the block is written after the leaf, whose `defeaters:`
        // names it; the source checks and is in the canonical layout.
        assert_eq!(
            fs::read_to_string(dir.path().join("argument/arg.inka")).expect("the source reads"),
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n    defeaters: leaf_is_assumed\n}\n\n\
             fiat leaf_is_assumed {\n    ```\n    nothing shows\n    that it is given\n    ```\n}\n"
        );
        let (passes, said) = checked(dir.path());
        assert!(passes, "{said}");
        assert!(formatted(dir.path()));
        // The defeater carries one hold, the reviewer's.
        let written = records_of(dir.path(), "alice");
        assert_eq!(labels_of(dir.path(), "alice"), ["hold", "accept"]);
        assert_eq!(written[0]["target"], "fiat:leaf_is_assumed");
        assert_eq!(written[0]["comment"], "raised in review");
        assert_eq!(written[0]["frontend"], "review");
        // The leaf is printed again with the defeater in it, and the
        // judgement asked again: the accept names the view printed last.
        let wrote = transcript
            .find("wrote defeater fiat:leaf_is_assumed on fiat:leaf\nrecorded hold of fiat:leaf_is_assumed\n")
            .expect("the defeater is said to be written");
        let again = &transcript[wrote..];
        assert_eq!(
            transcript.matches("[1/2] fiat:leaf ── pro").count(),
            2,
            "{transcript}"
        );
        assert!(again.contains("[1/2] fiat:leaf ── pro"), "{transcript}");
        assert!(
            again.contains("╭─ leaf_is_assumed ── defeater standing"),
            "{transcript}"
        );
        assert!(again.contains(LEAF_PROMPT), "{transcript}");
        let after = hash_on_page(dir.path(), "leaf");
        assert_ne!(after, before);
        assert_eq!(written[1]["target"], "fiat:leaf");
        assert_eq!(written[1]["view_hash"], after.as_str());

        // A defeater that cannot be written as typed is said, and is no
        // failure: the target is shown again.
        let (outcome, transcript, err) = session(
            "bob",
            dir.path(),
            false,
            "d\nleaf_is_assumed\nagain\n\n\nd\nnot an id\ntext\n\n\nq\n",
        );
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert_eq!(
            transcript.matches("the defeater is not written: ").count(),
            2,
            "{transcript}"
        );
        assert_eq!(
            records_of(dir.path(), "bob"),
            Vec::<serde_json::Value>::new()
        );
        assert!(formatted(dir.path()));
    }

    #[test]
    fn a_defeater_written_on_a_node_of_the_con_side_answers_it() {
        // Arrange: a counterclaim that lists nothing.
        let dir = project_with(ARGUED);
        phases(dir.path(), &["M0"], "M0");

        // Act: alice skips the leaf, and answers the doubt, which comes
        // before the root it argues against, with a deadline; then she
        // leaves.
        let transcript = walked(
            "alice",
            dir.path(),
            "s\nd\nanswer\nit is as strong as the evidence\n\nM0\n7\n1\nq\n",
        );

        // Assert: the phase of its deadline is chosen among the phases of
        // the project, by number; a name, and a number that is none of
        // them, are not taken.
        assert!(
            transcript.contains(
                "until: [0] none  [1] M0\nuntil (a number; none when empty) > please answer a \
                 number from 0 to 1\nuntil (a number; none when empty) > please answer a number \
                 from 0 to 1\nuntil (a number; none when empty) > wrote defeater"
            ),
            "{transcript}"
        );
        // The answer is written after the doubt, on the pro side, and holds
        // the reviewer's hold.
        assert!(
            transcript.contains("wrote defeater fiat:answer on fiat:doubt\n"),
            "{transcript}"
        );
        let source =
            fs::read_to_string(dir.path().join("argument/arg.inka")).expect("the source reads");
        assert!(
            source.ends_with(
                "fiat doubt {\n    ```\n    the claim is too strong\n    ```\n    defeaters: answer\n}\n\n\
                 fiat answer {\n    ```\n    it is as strong as the evidence\n    ```\n    until: M0\n}\n"
            ),
            "{source}"
        );
        assert!(checked(dir.path()).0);
        assert!(formatted(dir.path()));
        // Shown again, the doubt now lists something: a resolved is on
        // offer.
        let again = transcript
            .rsplit_once("fiat:doubt ── con")
            .expect("the doubt is shown again")
            .1;
        assert!(again.contains("╭─ answer ── "), "{transcript}");
    }

    #[test]
    fn a_hold_turned_into_a_defeater_is_released_and_the_judgement_is_asked_again() {
        // Arrange: bob holds the leaf.
        let dir = project_with(CLAIM);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("nothing shows that it is given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let hold = hold_on(dir.path(), "leaf");

        // Act: alice accepts the leaf, turns bob's hold into a defeater
        // with the text of its comment, and, asked again, places a hold.
        let transcript = walked(
            "alice",
            dir.path(),
            "a\nt\nleaf_is_assumed\n\n\nh\nnot before this is answered\nq\n",
        );

        // Assert: the defeater, the reviewer's hold on it, and the release
        // of the old hold, whose comment names the defeater.
        let written = records_of(dir.path(), "alice");
        assert_eq!(labels_of(dir.path(), "alice"), ["hold", "release", "hold"]);
        assert_eq!(written[0]["target"], "fiat:leaf_is_assumed");
        assert_eq!(written[0]["comment"], "raised in review");
        assert_eq!(written[1]["re"], hold.as_str());
        assert_eq!(
            written[1]["comment"],
            "turned into defeater leaf_is_assumed"
        );
        let source =
            fs::read_to_string(dir.path().join("argument/arg.inka")).expect("the source reads");
        assert!(
            source.ends_with(
                "fiat leaf_is_assumed {\n    ```\n    nothing shows that it is given\n    ```\n}\n"
            ),
            "{source}"
        );
        assert!(checked(dir.path()).0);
        assert!(formatted(dir.path()));
        // The leaf is stopped by the defeater, and no longer by the hold.
        let inka_core::wire::Page::Argument(page) =
            inka_core::wire::page(dir.path(), None, inka_core::identity::Issuers::shipped())
        else {
            panic!("the project presents");
        };
        let leaf = page
            .nodes
            .iter()
            .find(|node| node.id == "leaf")
            .expect("the leaf");
        let holders: Vec<&str> = leaf
            .holds
            .iter()
            .map(|hold| hold.by.reviewer.as_str())
            .collect();
        assert_eq!(holders, ["alice"]);
        // No accept was recorded on the view she was first shown: the leaf
        // is printed again with the defeater, and the judgement asked
        // again; the hold chosen then is on the view printed then.
        let turned = transcript
            .find(&format!("recorded release of {hold} (on fiat:leaf)\n"))
            .expect("the release is said");
        let again = &transcript[turned..];
        assert!(again.contains("[1/2] fiat:leaf ── pro"), "{transcript}");
        assert!(
            again.contains("╭─ leaf_is_assumed ── defeater standing"),
            "{transcript}"
        );
        assert!(again.contains(LEAF_PROMPT), "{transcript}");
        assert!(!transcript.contains("recorded accept"), "{transcript}");
        assert_eq!(written[2]["target"], "fiat:leaf");
        assert_eq!(written[2]["comment"], "not before this is answered");
        assert_eq!(
            written[2]["view_hash"],
            hash_on_page(dir.path(), "leaf").as_str()
        );

        // Asked again, an accept is recorded when no hold is left, and an
        // abstain is an abstain.
        for (answer, label) in [("a", "accept"), ("b", "abstain")] {
            let dir = project_with(CLAIM);
            record_from_elsewhere(
                dir.path(),
                "bob",
                inka_core::recording::Operation::Hold {
                    target: "leaf".to_owned(),
                    comment: Some("nothing shows that it is given".to_owned()),
                },
                "2026-11-02T00:00:00Z",
            );
            walked(
                "alice",
                dir.path(),
                &format!("a\nt\nleaf_is_assumed\nanother text\n\n\n{answer}\nq\n"),
            );
            assert_eq!(
                labels_of(dir.path(), "alice"),
                ["hold", "release", label],
                "{answer}"
            );
            assert_eq!(
                records_of(dir.path(), "alice")[2]["view_hash"],
                hash_on_page(dir.path(), "leaf").as_str()
            );
        }
    }

    // --- A walk narrowed by tags -------------------------------------------

    /// A session of `approver` over `dir` narrowed by `tags`.
    fn tagged(approver: &str, dir: &Path, tags: &[&str], answers: &str) -> (Outcome, String) {
        tagged_as(
            Action::Interactive { all: false },
            approver,
            dir,
            tags,
            answers,
        )
    }

    /// `action` of `approver` over `dir` narrowed by `tags`: a session, with
    /// or without `--all`, or the list.
    fn tagged_as(
        action: Action,
        approver: &str,
        dir: &Path,
        tags: &[&str],
        answers: &str,
    ) -> (Outcome, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::new(
                Vec::new(),
                &tags.iter().map(|&tag| tag.to_owned()).collect::<Vec<_>>(),
                &[],
                QueueOrder::default(),
            ),
            verbose: false,
            action,
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (outcome, String::from_utf8(out).expect("UTF-8"))
    }

    /// `action` of `approver` over `dir` under `choice`.
    fn chosen_as(action: Action, dir: &Path, choice: QueueChoice, answers: &str) -> String {
        let request = Request {
            approver: "alice".to_owned(),
            device: None,
            choice,
            verbose: false,
            action,
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(dir, &request, session, &mut out, &mut err, false).expect("writing to vecs succeeds");
        String::from_utf8(out).expect("UTF-8")
    }

    #[test]
    fn the_list_is_narrowed_by_state_and_says_so_over_the_whole_queue() {
        // Arrange: bob holds the leaf.
        let dir = project_with(TAGGED);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let on_hold = QueueChoice::new(
            vec![inka_core::queue::StateFilter::OnHold],
            &[],
            &[],
            QueueOrder::default(),
        );

        // Act
        let listed = chosen_as(Action::List, dir.path(), on_hold, "");

        // Assert: the summary is the whole queue's; below it, the held leaf
        // alone, and the hold on it.
        assert!(listed.starts_with("3 targets need review\n"), "{listed}");
        assert!(
            listed.contains(
                "showing only what is on-hold: 1 of 3 targets and 1 of 1 holds are listed; \
                 the line above is of the whole argument\n"
            ),
            "{listed}"
        );
        assert!(!listed.contains("Not accepted"), "{listed}");
        assert!(listed.contains("fiat:leaf"), "{listed}");
    }

    #[test]
    fn the_order_applies_within_each_state_and_to_the_walk_and_is_no_filter() {
        let dir = project_with(TAGGED);
        let order = |order| QueueChoice::new(Vec::new(), &[], &[], order);
        let position =
            |text: &str, id: &str| text.find(id).unwrap_or_else(|| panic!("{id} in {text}"));

        // From the roots down: the root before the twin before the leaf.
        let listed = chosen_as(Action::List, dir.path(), order(QueueOrder::RootsDown), "");
        assert!(!listed.contains("showing only"), "{listed}");
        assert!(
            position(&listed, "objective:root") < position(&listed, "fiat:twin"),
            "{listed}"
        );
        assert!(
            position(&listed, "fiat:twin") < position(&listed, "fiat:leaf"),
            "{listed}"
        );

        // By id, the walk visits leaf, root, twin.
        let walked = chosen_as(
            Action::Interactive { all: false },
            dir.path(),
            order(QueueOrder::ById),
            "s\ns\ns\n",
        );
        assert!(walked.contains("[1/3] fiat:leaf"), "{walked}");
        assert!(walked.contains("[2/3] objective:root"), "{walked}");
        assert!(walked.contains("[3/3] fiat:twin"), "{walked}");
        assert!(walked.ends_with("targets remaining: 3\n"), "{walked}");
    }

    const TAGGED: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        twin\n}\n\n\
                          fiat leaf #mass #given {\n    ```\n    the leaf is given\n    ```\n}\n\n\
                          fiat twin #given {\n    ```\n    the twin is given\n    ```\n}\n";

    #[test]
    fn a_tag_narrows_the_walk_to_the_targets_that_carry_it() {
        // Arrange
        let dir = project_with(TAGGED);
        let key = "a";

        // Act: only what carries both tags is walked, and judged.
        let (outcome, transcript) = tagged(
            "alice",
            dir.path(),
            &["given", "#mass"],
            &format!("{key}\n{key}\n{key}\n"),
        );

        // Assert: the walk says what it is narrowed to, and that what
        // remains to review is not narrowed.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(
            transcript.starts_with(
                "showing only what carries #given #mass: 1 of 3 targets and 0 of 0 holds \
                 are listed; what remains to review is of the whole argument\n"
            ),
            "{transcript}"
        );
        assert!(transcript.contains("[1/1] fiat:leaf"), "{transcript}");
        assert!(!transcript.contains("fiat:twin ──"), "{transcript}");
        assert!(!transcript.contains("objective:root ──"), "{transcript}");
        assert!(
            transcript.contains("decisions recorded: 1;"),
            "{transcript}"
        );

        // Without the tags, the two others are still to review.
        let (_, rest) = tagged("alice", dir.path(), &[], "q\n");
        assert!(rest.contains("[1/2] fiat:twin"), "{rest}");
    }

    #[test]
    fn what_remains_is_counted_over_the_whole_argument_under_a_tag() {
        // Arrange
        let dir = project_with(TAGGED);

        // Act: the one target that carries the tag is accepted.
        let (outcome, transcript) = tagged("alice", dir.path(), &["mass"], "a\n");

        // Assert: the twin and the root are still to review, and are
        // counted; none of what remains carries the tag.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(
            transcript
                .ends_with("decisions recorded: 1; targets remaining: 2 (0 of them with #mass)\n"),
            "{transcript}"
        );

        // A target that carries the tag and was skipped is counted in
        // both figures; without a tag there is one figure.
        let (_, skipped) = tagged("alice", dir.path(), &["#given"], "s\n");
        assert!(
            skipped
                .ends_with("decisions recorded: 0; targets remaining: 2 (1 of them with #given)\n"),
            "{skipped}"
        );
        let (_, plain) = tagged("alice", dir.path(), &[], "s\ns\n");
        assert!(
            plain.ends_with("decisions recorded: 0; targets remaining: 2\n"),
            "{plain}"
        );
    }

    #[test]
    fn a_hold_recorded_under_a_tag_its_node_no_longer_carries_is_offered_on_its_own() {
        // Arrange: bob holds the leaf while it carries `mass`; then the tag
        // is taken off the leaf. The hold keeps the tags it was recorded
        // with, and is in force on a node the filter does not list.
        let dir = project_with(TAGGED);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        fs::write(
            dir.path().join("argument/arg.inka"),
            TAGGED.replace("fiat leaf #mass #given {", "fiat leaf #given {"),
        )
        .expect("the argument writes");
        let hold = hold_on(dir.path(), "leaf");

        // The list narrowed to the tag lists the hold, and no target.
        let (_, list) = tagged_as(Action::List, "alice", dir.path(), &["mass"], "");
        assert!(
            list.contains("0 of 3 targets and 1 of 1 holds are listed"),
            "{list}"
        );
        assert!(list.contains("Holds in force (1)"), "{list}");

        // Act: the walk narrowed to the tag; alice releases the hold.
        let (outcome, transcript) = tagged("alice", dir.path(), &["mass"], "l\nit is given\nq\n");

        // Assert: the walk agrees with the list. The hold is shown on its
        // own, with who placed it, where it is in force and its text, and
        // takes the choices of a hold; the leaf, which does not carry the
        // tag, is not shown for a judgement.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(
            transcript.starts_with(
                "showing only what carries #mass: 0 of 3 targets and 1 of 1 holds are listed"
            ),
            "{transcript}"
        );
        assert!(
            !transcript.contains("nothing that is listed needs a decision"),
            "{transcript}"
        );
        assert!(
            transcript.contains("── Hold on a node that is not listed ─"),
            "{transcript}"
        );
        assert!(
            transcript.contains(&format!(
                "  {hold} by ? bob in inka review on fiat:leaf: not given (in force on leaf)\n    the text it was \
                 placed on:\n"
            )),
            "{transcript}"
        );
        assert!(
            transcript.contains("re[l]ease hold  a[b]stain  [s]kip  [q]uit > "),
            "{transcript}"
        );
        assert!(!transcript.contains("] fiat:leaf ──"), "{transcript}");
        assert_eq!(labels_of(dir.path(), "alice"), ["release"]);
        assert!(
            transcript
                .ends_with("decisions recorded: 1; targets remaining: 3 (0 of them with #mass)\n"),
            "{transcript}"
        );

        // With the hold gone, the narrowed walk has nothing to ask.
        let (_, after) = tagged("alice", dir.path(), &["mass"], "q\n");
        assert!(
            after.contains("nothing that is listed needs a decision"),
            "{after}"
        );
        assert!(!after.contains("Hold on a node"), "{after}");
    }

    #[test]
    fn under_a_tag_a_hold_on_a_walked_node_is_asked_about_only_when_it_was_recorded_under_the_tag()
    {
        // Arrange: bob holds the leaf while it carries `given` alone; then
        // the leaf is given `mass` as well. The hold keeps the tags it was
        // recorded with.
        let dir = project_with(&TAGGED.replace("fiat leaf #mass #given {", "fiat leaf #given {"));
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        fs::write(dir.path().join("argument/arg.inka"), TAGGED).expect("the argument writes");

        // Act: a walk narrowed to `mass` comes to the leaf; alice accepts.
        let (outcome, transcript) = tagged("alice", dir.path(), &["mass"], "a\nq\n");

        // Assert: the hold was not recorded under `mass`: the filter does
        // not list it, and it is not asked about. It is in force all the
        // same, and keeps the accept from being recorded.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(transcript.contains("[1/1] fiat:leaf"), "{transcript}");
        assert!(!transcript.contains("re[l]ease hold"), "{transcript}");
        assert!(
            transcript.contains("no accept recorded: 1 hold remains on fiat:leaf\n"),
            "{transcript}"
        );

        // Narrowed to `given`, which the hold was recorded under, it is.
        let (_, given) = tagged("alice", dir.path(), &["given"], "a\ns\nq\n");
        assert!(
            given.contains(" by ? bob in inka review on fiat:leaf: not given\n"),
            "{given}"
        );
        assert!(given.contains("re[l]ease hold"), "{given}");
    }

    /// A session of `approver` over `dir` narrowed by `tags`, reading the
    /// clock from `now`.
    fn tagged_at(
        approver: &str,
        dir: &Path,
        tags: &[&str],
        answers: &str,
        now: &mut dyn FnMut() -> Timestamp,
    ) -> (Outcome, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::new(
                Vec::new(),
                &tags.iter().map(|&tag| tag.to_owned()).collect::<Vec<_>>(),
                &[],
                QueueOrder::default(),
            ),
            verbose: false,
            action: Action::Interactive { all: false },
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (outcome, String::from_utf8(out).expect("UTF-8"))
    }

    /// Bob's hold on the leaf of [`TAGGED`], recorded while the leaf carries
    /// `mass`, which is then taken off it: a hold the filter lists, on a
    /// node it does not.
    fn held_under_a_tag_since_removed() -> (tempfile::TempDir, String) {
        let dir = project_with(TAGGED);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        fs::write(
            dir.path().join("argument/arg.inka"),
            TAGGED.replace("fiat leaf #mass #given {", "fiat leaf #given {"),
        )
        .expect("the argument writes");
        let hold = hold_on(dir.path(), "leaf");
        (dir, hold)
    }

    #[test]
    fn an_abstain_on_a_hold_shown_on_its_own_names_the_hold_and_is_not_asked_again() {
        // Arrange
        let (dir, hold) = held_under_a_tag_since_removed();

        // Act: in the walk narrowed to the tag, alice abstains on the hold.
        let (outcome, transcript) = tagged("alice", dir.path(), &["mass"], "b\nq\n");

        // Assert: the abstain refers to the hold.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        let written = records_of(dir.path(), "alice");
        assert_eq!(written.len(), 1, "{transcript}");
        assert_eq!(written[0]["label"], "abstain");
        assert_eq!(written[0]["re"], hold.as_str());

        // The next session does not ask her about it; the list still
        // shows it, since it is in force.
        let (_, again) = tagged("alice", dir.path(), &["mass"], "q\n");
        assert!(
            !again.contains("Hold on a node that is not listed"),
            "{again}"
        );
        assert!(!again.contains("re[l]ease hold"), "{again}");
        let (_, list) = tagged_as(Action::List, "alice", dir.path(), &["mass"], "");
        assert!(list.contains("Holds in force (1)"), "{list}");
        assert!(list.contains(&hold), "{list}");
    }

    #[test]
    fn a_hold_shown_on_its_own_that_comes_to_fail_the_result_is_asked_about_as_such() {
        // Arrange: while alice releases the hold, its node is taken out of
        // the argument with what listed it: the hold is in force on no
        // node, and fails the overall result.
        let (dir, _) = held_under_a_tag_since_removed();
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(
                    dir.path().join("argument/arg.inka"),
                    "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
                     fiat kept {\n    ```\n    something else\n    ```\n}\n",
                )
                .expect("the argument writes");
            }
            tick()
        };

        // Act: release the hold, and again on the project as it reads now.
        let (outcome, transcript) = tagged_at(
            "alice",
            dir.path(),
            &["mass"],
            "l\nit is given\nl\nit is given\nq\n",
            &mut now,
        );

        // Assert: the first release is not recorded on a project that
        // changed. The hold is not lost for that: it is asked about as a
        // hold without a target, with a reattachment on offer, and the
        // release is recorded.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        let (before, after) = transcript
            .split_once("showing it again as it reads now\n")
            .unwrap_or_else(|| panic!("the project changed in:\n{transcript}"));
        assert!(
            before.contains("── Hold on a node that is not listed ─"),
            "{transcript}"
        );
        assert!(after.contains("── Hold without a target ─"), "{transcript}");
        assert!(
            after.contains("re[l]ease hold  r[e]attach hold  a[b]stain  [s]kip  [q]uit > "),
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["release"], "{transcript}");
    }

    #[test]
    fn a_target_that_loses_the_tag_during_the_session_is_left_out() {
        // Arrange: the leaf and the twin both carry `mass`. While alice
        // judges the leaf, the tag is taken off the twin.
        let both = TAGGED.replace("fiat twin #given {", "fiat twin #mass #given {");
        let dir = project_with(&both);
        // The session reads the clock once when it starts.
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(
                    dir.path().join("argument/arg.inka"),
                    both.replace("fiat twin #mass #given {", "fiat twin #given {"),
                )
                .expect("the argument writes");
            }
            tick()
        };

        // Act: accept the leaf, and again as it is shown again.
        let (outcome, transcript) =
            tagged_at("alice", dir.path(), &["mass"], "a\na\nq\n", &mut now);

        // Assert: the twin, which carried the tag when the walk was
        // built, is not shown for a judgement, and that is said. What
        // remains is counted over the whole argument all the same.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(
            transcript.contains("fiat:twin no longer carries #mass: left out of this walk\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("] fiat:twin ──"), "{transcript}");
        assert!(
            transcript
                .ends_with("decisions recorded: 1; targets remaining: 2 (0 of them with #mass)\n"),
            "{transcript}"
        );
    }

    #[test]
    fn with_all_and_a_tag_only_the_judged_targets_that_carry_it_are_offered() {
        // Arrange: alice has accepted the leaf, which carries `mass`, and
        // the twin, which does not.
        let dir = project_with(TAGGED);
        let first = walked("alice", dir.path(), "a\na\nq\n");
        assert_eq!(first.matches("recorded accept of").count(), 2, "{first}");

        // Without `--all`, nothing that carries the tag is left to decide.
        let (_, narrowed) = tagged("alice", dir.path(), &["mass"], "q\n");
        assert!(!narrowed.contains("] fiat:leaf ──"), "{narrowed}");

        // Act: every target that carries the tag, those judged among them.
        let (outcome, transcript) = tagged_as(
            Action::Interactive { all: true },
            "alice",
            dir.path(),
            &["mass"],
            "s\ns\ns\n",
        );

        // Assert: the leaf is offered, with her judgement on it; the twin,
        // judged as well, and the root, which is not, are not.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(transcript.contains("[1/1] fiat:leaf ──"), "{transcript}");
        assert!(
            transcript.contains("your judgement: accept"),
            "{transcript}"
        );
        assert!(!transcript.contains("fiat:twin ──"), "{transcript}");
        assert!(!transcript.contains("objective:root ──"), "{transcript}");
        assert!(
            transcript
                .ends_with("decisions recorded: 0; targets remaining: 1 (0 of them with #mass)\n"),
            "{transcript}"
        );
    }

    #[test]
    fn a_tag_narrows_the_holds_a_session_starts_with() {
        // Arrange: bob holds the leaf and the twin, which are then taken
        // out with what listed them: two holds fail the overall result.
        let dir = project_with(TAGGED);
        for (target, instant) in [
            ("leaf", "2026-11-02T00:00:00Z"),
            ("twin", "2026-11-02T00:00:01Z"),
        ] {
            record_from_elsewhere(
                dir.path(),
                "bob",
                inka_core::recording::Operation::Hold {
                    target: target.to_owned(),
                    comment: Some(format!("not {target}")),
                },
                instant,
            );
        }
        fs::write(
            dir.path().join("argument/arg.inka"),
            "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
             fiat kept {\n    ```\n    something else\n    ```\n}\n",
        )
        .expect("the argument writes");

        // Act: a session narrowed to `mass` skips the one hold it is asked
        // about.
        let (_, transcript) = tagged("alice", dir.path(), &["mass"], "s\nq\n");

        // Assert: only the hold recorded on the node that carried the tag.
        assert!(
            transcript
                .starts_with("showing only what carries #mass: 0 of 2 targets and 1 of 2 holds"),
            "{transcript}"
        );
        assert_eq!(
            transcript.matches("── Hold without a target ─").count(),
            1,
            "{transcript}"
        );
        assert!(
            transcript.contains("on fiat:leaf: not leaf"),
            "{transcript}"
        );
        assert!(!transcript.contains("not twin"), "{transcript}");
    }

    #[test]
    fn a_listed_node_of_the_con_side_and_a_held_structure_are_named_as_the_page_gives_them() {
        // Arrange: the root lists a structure that bob holds, a counterclaim
        // that is resolved, and one that is marked resolved while nothing it
        // lists defeats it yet.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: part\n    defeaters:\n        doubt,\n        open\n}\n\n\
             structure part {\n    ```\n    the part claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    too strong\n    ```\n    defeaters: answer\n}\n\n\
             fiat answer {\n    ```\n    as strong as the evidence\n    ```\n}\n\n\
             fiat open {\n    ```\n    too wide\n    ```\n    defeaters: reply\n}\n\n\
             fiat reply {\n    ```\n    as wide as the evidence\n    ```\n}\n",
        );
        let accept = |target: &str| inka_core::recording::Operation::Accept {
            target: target.to_owned(),
            comment: None,
            until: None,
        };
        record_from_elsewhere(
            dir.path(),
            "alice",
            accept("answer"),
            "2026-11-02T00:00:00Z",
        );
        record_from_elsewhere(dir.path(), "alice", accept("doubt"), "2026-11-02T00:00:01Z");
        record_from_elsewhere(dir.path(), "alice", accept("open"), "2026-11-02T00:00:02Z");
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "part".to_owned(),
                comment: Some("the split is wrong".to_owned()),
            },
            "2026-11-02T00:00:03Z",
        );

        // Act: the local view of the root, as a review prints it.
        let reading =
            Reading::take(dir.path(), Reviewing::unsigned("carol")).expect("the project reads");
        let (item, node) = reading.target("root").expect("the root takes a decision");
        let statuses = statuses_of(&reading.page.snapshot.nodes);
        let mut out = Vec::new();
        write_target(
            node,
            item,
            1,
            1,
            &reading.argument.view,
            &statuses,
            PLAIN,
            &mut out,
        )
        .expect("writing to a vec succeeds");
        let shown = String::from_utf8(out).expect("UTF-8");

        // Assert: a counterclaim that no longer stops the root is resolved,
        // with nothing to add.
        assert!(shown.contains("╭─ doubt ── defeater resolved ─"), "{shown}");
        let doubt = shown
            .split_once("╭─ doubt ──")
            .and_then(|(_, from)| from.split_once("╯"))
            .expect("the frame of the doubt")
            .0;
        assert!(!doubt.contains('├'), "{shown}");
        // One that stands with no cause of its own says what it waits for.
        assert!(shown.contains("╭─ open ── defeater standing ─"), "{shown}");
        assert!(
            shown.contains("│ nothing it lists defeats it yet"),
            "{shown}"
        );
        // A structure on hold says who holds it and not why: the comment
        // argues about what the structure lists, which is not shown here.
        assert!(shown.contains("╭─ part ── blamed ─"), "{shown}");
        assert!(
            shown.contains("│ on hold by ? bob in inka review"),
            "{shown}"
        );
        assert!(!shown.contains("the split is wrong"), "{shown}");
        assert!(!shown.contains("placed on structure:part"), "{shown}");
    }

    // --- Findings of the review of the walk ----------------------------------

    #[test]
    fn records_that_do_not_read_fail_the_check_instead_of_hiding_a_defeater() {
        // Arrange: a defeater no hold registers, and a record file with a
        // line that is no record.
        let dir = project_with(ARGUED);
        fs::create_dir(dir.path().join("records")).expect("the store creates");
        fs::write(
            dir.path().join("records/alice.jsonl"),
            "this is not a record\n",
        )
        .expect("the file writes");

        // Act
        let (passes, said) = checked(dir.path());

        // Assert: the check fails, and says what is wrong with the store.
        assert!(!passes, "{said}");
        assert!(said.contains("records"), "{said}");
        assert!(said.contains("alice.jsonl"), "{said}");
    }

    #[test]
    fn a_hold_reattached_at_the_start_puts_its_new_node_among_the_targets() {
        // Arrange: alice has accepted `kept`; bob's hold lost its node.
        let after = "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
                     fiat kept {\n    ```\n    something else\n    ```\n}\n";
        let dir = project_with(&format!("{CLAIM}\n{after}"));
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        fs::write(dir.path().join("argument/arg.inka"), after).expect("the argument writes");
        let first = walked("alice", dir.path(), "s\na\na\n");
        assert!(first.contains("recorded accept of fiat:kept"), "{first}");
        assert!(
            first.contains("recorded accept of objective:other"),
            "{first}"
        );

        // Act: with nothing left in her queue, she reattaches the hold to
        // `kept`, and then deals with it there.
        let transcript = walked("alice", dir.path(), "e\nkept\n\ns\ns\n");

        // Assert: `kept` is on hold now and is walked, though it was not a
        // target when the session started.
        let (_, after_the_hold) = transcript
            .split_once("recorded hold of fiat:kept\n")
            .expect("the hold is reattached");
        assert!(
            after_the_hold.contains("── [1/1] fiat:kept ── pro ── on hold ─"),
            "{transcript}"
        );
        assert!(
            !transcript.contains("nothing needs a decision"),
            "{transcript}"
        );

        // Quitting at the hold walks nothing; and with nothing to ask and
        // nothing to walk, that is said once.
        let dir = project_with(CLAIM);
        walked("alice", dir.path(), "a\na\n");
        let done = walked("alice", dir.path(), "");
        assert_eq!(
            done.matches("nothing needs a decision").count(),
            1,
            "{done}"
        );
    }

    #[test]
    fn a_target_that_changed_sides_while_it_was_on_screen_is_shown_again() {
        // Arrange: while alice has the leaf on screen as a supporter, the
        // root lists it as a defeater instead. Its own text is untouched.
        let supporter = "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        base,\n        leaf\n}\n\n\
                         fiat base {\n    ```\n    the base\n    ```\n}\n\n\
                         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";
        let defeater = supporter.replace(
            "    supporters:\n        base,\n        leaf\n",
            "    supporters: base\n    defeaters: leaf\n",
        );
        let dir = project_with(supporter);
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(dir.path().join("argument/arg.inka"), &defeater)
                    .expect("the argument writes");
            }
            tick()
        };

        // Act: she skips the base and accepts the leaf as it was shown;
        // shown it again, she leaves.
        let (outcome, transcript, err) = run_session("alice", dir.path(), b"s\na\nq\n", &mut now);

        // Assert: no accept, and no resolved in its place; the leaf is
        // shown again, on the side it is on now.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains("showing it again as it reads now"),
            "{transcript}"
        );
        assert!(
            transcript.contains("fiat:leaf ── pro ── not accepted"),
            "{transcript}"
        );
        assert!(transcript.contains("fiat:leaf ── con ── "), "{transcript}");
        assert!(!transcript.contains("recorded accept"), "{transcript}");
        assert!(!transcript.contains("recorded resolved"), "{transcript}");
        assert!(
            transcript.ends_with("decisions recorded: 0; targets remaining: 3\n"),
            "{transcript}"
        );
        assert!(!dir.path().join("records").join("alice.jsonl").exists());
    }

    #[test]
    fn with_all_a_blocked_target_is_not_offered_a_decision() {
        // Arrange: a fiat whose deadline has passed.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        old\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat old {\n    ```\n    given until the first phase\n    ```\n    until: M0\n}\n",
        );
        phases(dir.path(), &["M0", "M1"], "M1");

        // Act
        let (outcome, transcript, err) = session("alice", dir.path(), true, &"s\n".repeat(6));

        // Assert: the two others are walked, and the expired one is not.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(transcript.contains("[1/2] fiat:leaf"), "{transcript}");
        assert!(transcript.contains("[2/2] objective:root"), "{transcript}");
        assert!(!transcript.contains("] fiat:old ──"), "{transcript}");
    }

    // --- Findings of the review of the defeater operations --------------------

    /// A project holding [`CLAIM`], in which bob holds the leaf.
    fn held_leaf() -> tempfile::TempDir {
        let dir = project_with(CLAIM);
        phases(dir.path(), &["M0"], "M0");
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("nothing shows that it is given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        dir
    }

    #[test]
    fn a_hold_turned_into_a_defeater_after_a_skipped_judgement_shows_the_target_again() {
        // Arrange
        let dir = held_leaf();

        // Act: alice gives no judgement, turns the hold into a defeater,
        // and, shown the leaf again, abstains.
        let transcript = walked("alice", dir.path(), "s\nt\nleaf_is_assumed\n\n\nb\nq\n");

        // Assert: the leaf is printed again with the defeater in it, and
        // the judgement is asked on that view.
        let (_, again) = transcript
            .split_once("recorded release of ")
            .expect("the hold is released");
        assert!(again.contains("[1/2] fiat:leaf ── pro"), "{transcript}");
        assert!(
            again.contains("╭─ leaf_is_assumed ── defeater standing"),
            "{transcript}"
        );
        assert!(again.contains(LEAF_PROMPT_WITH_PHASES), "{transcript}");
        assert_eq!(
            labels_of(dir.path(), "alice"),
            ["hold", "release", "abstain"]
        );
        assert_eq!(
            records_of(dir.path(), "alice")[2]["view_hash"],
            hash_on_page(dir.path(), "leaf").as_str()
        );
    }

    #[test]
    fn a_conversion_that_is_not_recorded_goes_back_to_the_target_before_the_hold() {
        // Arrange: while alice types the defeater, the leaf is reworded.
        let dir = held_leaf();
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(
                    dir.path().join("argument/arg.inka"),
                    CLAIM.replace("taken as given", "taken as given, more or less"),
                )
                .expect("the argument writes");
            }
            tick()
        };

        // Act: she skips the judgement and turns the hold into a defeater;
        // told that the project changed, she is shown the leaf as it reads
        // now, skips the judgement again, and turns the hold again.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"s\nt\nleaf_is_assumed\n\n\ns\nt\nleaf_is_assumed\n\n\nq\n",
            &mut now,
        );

        // Assert: nothing is written on a view she has not seen. After the
        // conversion that was not recorded comes the target, and then the
        // hold; the second conversion is on the view shown then.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        let (before, after) = transcript
            .split_once("showing it again as it reads now\n")
            .expect("the project is said to have changed");
        assert!(!before.contains("wrote defeater"), "{transcript}");
        let target = after
            .find("[1/2] fiat:leaf ── pro")
            .expect("the leaf is shown again");
        let hold = after
            .find("  hold sha256:")
            .expect("the hold is shown again");
        assert!(target < hold, "{transcript}");
        assert!(
            after[..hold].contains("taken as given, more or less"),
            "{transcript}"
        );
        assert!(
            after.contains("wrote defeater fiat:leaf_is_assumed on fiat:leaf\n"),
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["hold", "release"]);
        assert!(checked(dir.path()).0);
    }

    #[test]
    fn a_defeater_refused_as_typed_from_a_hold_goes_back_to_the_target_and_the_hold() {
        // Arrange
        let dir = held_leaf();

        // Act: an id that is no identifier; then, shown the leaf and the
        // hold again, she leaves the hold.
        let transcript = walked("alice", dir.path(), "s\nt\nnot an id\n\n\ns\ns\nq\n");

        // Assert
        let (_, after) = transcript
            .split_once("the defeater is not written: ")
            .expect("the id is refused");
        let target = after
            .find("[1/2] fiat:leaf ── pro")
            .expect("the leaf again");
        let hold = after.find("  hold sha256:").expect("the hold again");
        assert!(target < hold, "{transcript}");
        assert_eq!(labels_of(dir.path(), "alice"), Vec::<String>::new());
    }

    #[test]
    fn the_end_of_the_input_while_a_defeater_is_typed_writes_none() {
        let source = |dir: &Path| {
            fs::read_to_string(dir.join("argument/arg.inka")).expect("the source reads")
        };
        // The input ends at the id, in the text, and at the deadline; from
        // a hold, at the text, where an empty line would keep its comment.
        for input in [
            "d\n",
            "d\nleaf_is_assumed\n",
            "d\nleaf_is_assumed\nnothing shows it\n",
            "d\nleaf_is_assumed\nnothing shows it\n\n",
            "s\nt\nleaf_is_assumed\n",
            "s\nt\nleaf_is_assumed\n\n",
        ] {
            let dir = held_leaf();

            let (outcome, transcript, err) = session("alice", dir.path(), false, input);

            assert!(
                matches!(outcome, Outcome::Ok),
                "{input:?}: {transcript}{err}"
            );
            assert_eq!(source(dir.path()), CLAIM, "{input:?}: {transcript}");
            assert_eq!(
                labels_of(dir.path(), "alice"),
                Vec::<String>::new(),
                "{input:?}"
            );
            assert!(
                !transcript.contains("wrote defeater"),
                "{input:?}: {transcript}"
            );
        }
        // Where the text or the deadline was cut off, that is said.
        let dir = held_leaf();
        let (_, transcript, _) = session(
            "alice",
            dir.path(),
            false,
            "d\nleaf_is_assumed\nnothing shows it\n\n",
        );
        assert!(
            transcript.contains("the input ended; no defeater is written\n"),
            "{transcript}"
        );

        // An empty line at the deadline is an answer: none.
        let dir = held_leaf();
        let transcript = walked(
            "alice",
            dir.path(),
            "d\nleaf_is_assumed\nnothing shows it\n\n\nq\n",
        );
        assert!(
            transcript.contains("wrote defeater fiat:leaf_is_assumed"),
            "{transcript}"
        );
        assert!(!source(dir.path()).contains("until:"));
    }

    // --- A write of a defeater that fails part way ------------------------------

    /// Makes the directory of stored views of `dir` one nothing can be
    /// created in, so that a write of a defeater replaces the source and
    /// then fails on the view. `false` when the permission does not bind
    /// this process, as it does not bind a superuser: there is then no
    /// failure to arrange.
    #[cfg(unix)]
    fn views_locked(dir: &Path, locked: bool) -> bool {
        use std::os::unix::fs::PermissionsExt as _;

        let views = dir.join("records").join("views");
        let mode = if locked { 0o555 } else { 0o755 };
        fs::set_permissions(&views, fs::Permissions::from_mode(mode))
            .expect("the permissions are set");
        if !locked {
            return true;
        }
        let probe = views.join("probe");
        if fs::write(&probe, "").is_ok() {
            fs::remove_file(&probe).expect("the probe is removed");
            fs::set_permissions(&views, fs::Permissions::from_mode(0o755))
                .expect("the permissions are set");
            return false;
        }
        true
    }

    /// The approvers of the holds the page gives on the node `id`, with the
    /// comment of each.
    fn holders_of(dir: &Path, id: &str) -> Vec<(String, String)> {
        let inka_core::wire::Page::Argument(page) =
            inka_core::wire::page(dir, None, inka_core::identity::Issuers::shipped())
        else {
            panic!("the project presents");
        };
        page.nodes
            .iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("`{id}` is on the page"))
            .holds
            .iter()
            .map(|hold| (hold.by.reviewer.clone(), hold.comment.clone()))
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_raise_that_fails_part_way_writes_nothing_and_succeeds_once_the_fault_is_gone() {
        // Arrange: the store exists, and no view can be added to it: the
        // source is replaced, and the view after it cannot be.
        let dir = held_leaf();
        let before = store_of(dir.path());
        if !views_locked(dir.path(), true) {
            return;
        }
        let input = "s\ns\nd\nroot_is_wide\nthe root claims too much\n\n\nq\n";

        // Act: alice raises a defeater on the root.
        let (outcome, transcript, err) = session("alice", dir.path(), false, input);
        views_locked(dir.path(), false);

        // Assert: the write failed, which is a failure of the session, and
        // nothing of it remains: the source is byte for byte what it was,
        // and there is no record. The reviewer is told that, and nothing of
        // a defeater left behind.
        assert!(matches!(outcome, Outcome::Failed), "{transcript}{err}");
        assert!(err.contains("error: failed to write "), "{err}");
        assert!(err.contains("; nothing was written\n"), "{err}");
        assert!(!err.contains("note:"), "{err}");
        assert_eq!(
            fs::read_to_string(dir.path().join("argument/arg.inka")).expect("the source reads"),
            CLAIM
        );
        assert_eq!(store_of(dir.path()), before);
        assert!(checked(dir.path()).0);

        // Act & Assert: with the fault gone, the same answers write it.
        let transcript = walked("alice", dir.path(), input);
        assert!(
            transcript.contains("wrote defeater fiat:root_is_wide on objective:root\n"),
            "{transcript}"
        );
        assert_eq!(
            holders_of(dir.path(), "root_is_wide"),
            [("alice".to_owned(), "raised in review".to_owned())]
        );
        assert!(checked(dir.path()).0);
    }

    #[cfg(unix)]
    #[test]
    fn a_conversion_that_fails_part_way_writes_nothing_and_succeeds_once_the_fault_is_gone() {
        // Arrange: bob holds the leaf, and no view can be added to the
        // store.
        let dir = held_leaf();
        let before = store_of(dir.path());
        if !views_locked(dir.path(), true) {
            return;
        }
        let input = "s\nt\nleaf_is_assumed\n\n\nq\n";

        // Act: alice turns the hold into a defeater.
        let (outcome, transcript, err) = session("alice", dir.path(), false, input);
        views_locked(dir.path(), false);

        // Assert: nothing of the write remains. The source is as it was,
        // the hold is in force and not released, and no record was added.
        assert!(matches!(outcome, Outcome::Failed), "{transcript}{err}");
        assert!(err.contains("; nothing was written\n"), "{err}");
        assert!(!err.contains("note:"), "{err}");
        assert_eq!(
            fs::read_to_string(dir.path().join("argument/arg.inka")).expect("the source reads"),
            CLAIM
        );
        assert_eq!(store_of(dir.path()), before);
        assert_eq!(
            holders_of(dir.path(), "leaf"),
            [(
                "bob".to_owned(),
                "nothing shows that it is given".to_owned()
            )]
        );

        // Act & Assert: with the fault gone, the same answers convert it.
        walked("alice", dir.path(), input);
        assert_eq!(holders_of(dir.path(), "leaf"), []);
        assert_eq!(
            holders_of(dir.path(), "leaf_is_assumed"),
            [("alice".to_owned(), "raised in review".to_owned())]
        );
        assert!(checked(dir.path()).0);
    }

    /// The source of [`CLAIM`] with the defeater `leaf_is_assumed` written
    /// on the leaf, as a conversion of bob's hold writes it.
    const HALF_DONE: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
                             fiat leaf {\n    ```\n    taken as given\n    ```\n    defeaters: leaf_is_assumed\n}\n\n\
                             fiat leaf_is_assumed {\n    ```\n    nothing shows that it is given\n    ```\n}\n";

    #[test]
    fn what_a_crash_between_the_source_and_the_records_leaves_is_found_and_mended() {
        // Arrange: the state a crash leaves after the source of a
        // conversion is replaced and before its records are — written here
        // as it is, since a failure that is no crash is put back. The
        // defeater is in the source with no hold, and the hold it was
        // written from is not released.
        let dir = held_leaf();
        let hold = hold_on(dir.path(), "leaf");
        fs::write(dir.path().join("argument/arg.inka"), HALF_DONE).expect("the source writes");
        assert_eq!(holders_of(dir.path(), "leaf_is_assumed"), []);
        assert_eq!(holders_of(dir.path(), "leaf").len(), 1);

        // Assert: the check fails and names the defeater.
        let (passes, said) = checked(dir.path());
        assert!(!passes, "{said}");
        assert!(
            said.contains("defeater `leaf_is_assumed` is not registered"),
            "{said}"
        );

        // Act: the next session, of anyone, registers it; and the hold is
        // released by hand, with a reason.
        let next = walked("carol", dir.path(), "q\n");
        assert!(
            next.starts_with("registered fiat:leaf_is_assumed from source"),
            "{next}"
        );
        record_from_elsewhere(
            dir.path(),
            "carol",
            inka_core::recording::Operation::Release {
                hold: hold.parse().expect("an identifier"),
                comment: Some("turned into defeater leaf_is_assumed by hand".to_owned()),
            },
            "2026-11-03T00:00:00Z",
        );

        // Assert: the state is the one a conversion that succeeds gives —
        // the leaf is held by nothing and stopped by the defeater, which
        // carries one hold — apart from whose that hold is and what it
        // says: the session's, `registered from source`.
        assert_eq!(holders_of(dir.path(), "leaf"), []);
        assert_eq!(
            holders_of(dir.path(), "leaf_is_assumed"),
            [("carol".to_owned(), "registered from source".to_owned())]
        );
        let (passes, said) = checked(dir.path());
        assert!(passes, "{said}");
        // What it is compared with: the same conversion, with nothing in
        // its way.
        let clean = held_leaf();
        walked("alice", clean.path(), "s\nt\nleaf_is_assumed\n\n\nq\n");
        assert_eq!(holders_of(clean.path(), "leaf"), []);
        assert_eq!(
            holders_of(clean.path(), "leaf_is_assumed"),
            [("alice".to_owned(), "raised in review".to_owned())]
        );
        assert_eq!(
            fs::read_to_string(clean.path().join("argument/arg.inka")).expect("the source reads"),
            HALF_DONE
        );
    }

    #[test]
    fn a_write_that_was_not_all_put_back_tells_the_reviewer_only_what_is_known() {
        use inka_core::records::StoreError;

        let raise = |from_hold: Option<&str>| core_review::Raise {
            on: "leaf".to_owned(),
            id: "leaf_is_assumed".to_owned(),
            description: "text".to_owned(),
            until: None,
            from_hold: from_hold.map(|id| id.parse().expect("an identifier")),
        };
        let store = Path::new("project/records");
        let failed = |left: &[&str], changed: &[&str], unread: &[&str]| {
            let paths = |named: &[&str]| named.iter().map(PathBuf::from).collect();
            DecideError::Store(StoreError::WriteLeft {
                path: "project/records/alice.jsonl".into(),
                source: std::io::Error::other("the disk is full"),
                left: paths(left),
                changed: paths(changed),
                unread: paths(unread),
            })
        };
        let hold = format!("sha256:{}", "a".repeat(64));
        let said = |error: &DecideError, from_hold: bool| {
            walk::left_by(
                error,
                &raise(from_hold.then_some(hold.as_str())),
                store,
                Path::new("project"),
                "alice",
            )
            .expect("something was left")
        };
        let source = "project/argument/arg.inka";
        let view = "project/records/views/abc.json";
        // What to do while the defeater may be in the source: always in
        // this order, and always conditional.
        let steps = "If it is there: run `inka check project`; start `inka review --path \
                     project --as alice`, which registers a defeater that is not registered; \
                     see with `inka review --path project --as alice --list` that a hold is in \
                     force on `leaf_is_assumed`, and if none is, place one with `inka review \
                     --path project --as alice leaf_is_assumed --hold --comment <why>`";
        let release = format!(
            "; release the hold {hold} it was to be written from only once a hold is in force \
             on `leaf_is_assumed`, with `inka review --path project --as alice --release \
             {hold} --comment <why>`"
        );

        // A write that was put back leaves nothing to say beyond its error.
        let put_back = DecideError::Store(StoreError::Write {
            path: "project/records/alice.jsonl".into(),
            source: std::io::Error::other("the disk is full"),
        });
        assert_eq!(
            walk::left_by(
                &put_back,
                &raise(None),
                store,
                Path::new("project"),
                "alice"
            ),
            None
        );
        assert!(put_back.to_string().ends_with("; nothing was written"));

        // The source left as the write made it, which was read and
        // compared: the defeater is in it. The release is conditional.
        let known = failed(&[source], &[], &[]);
        assert_eq!(
            said(&known, false),
            format!(
                "note: the source was left as this write made it, with the defeater \
                 `leaf_is_assumed` in it and without its records. {steps}"
            )
        );
        assert_eq!(
            said(&known, true),
            format!(
                "note: the source was left as this write made it, with the defeater \
                 `leaf_is_assumed` in it and without its records. {steps}{release}"
            )
        );

        // The source changed by something else, or not read back: what is
        // in it is not claimed, and the reviewer is told to look.
        for unknown in [
            failed(&[], &[source], &[]),
            failed(&[], &[], &[source]),
            failed(&[view], &[], &[source]),
        ] {
            assert_eq!(
                said(&unknown, true),
                format!(
                    "note: whether the defeater `leaf_is_assumed` is in the source is not \
                     known: look at it, and see that the defeater is there and is listed under \
                     `defeaters:` of `leaf`. {steps}{release}"
                )
            );
        }

        // Only files of the store left: the source was put back, and no
        // defeater is in it. Nothing tells the reviewer to release a hold.
        for stored in [failed(&[view], &[], &[]), failed(&[], &[], &[view])] {
            assert_eq!(
                said(&stored, true),
                format!(
                    "note: the source was put back, and the defeater `leaf_is_assumed` is not \
                     in it: the files named above are of the record store, and records may name \
                     them — `inka check project` says whether the store is sound; the hold \
                     {hold} it was to be written from stands, and the conversion can be tried \
                     again"
                )
            );
            assert!(!said(&stored, true).contains("--release"));
            assert!(said(&stored, false).ends_with("; it can be raised again"));
        }
    }

    #[test]
    fn a_record_file_left_behind_makes_the_note_say_that_the_records_may_be_there() {
        use inka_core::records::StoreError;

        let hold = format!("sha256:{}", "a".repeat(64));
        let raise = |from_hold: bool| core_review::Raise {
            on: "leaf".to_owned(),
            id: "leaf_is_assumed".to_owned(),
            description: "text".to_owned(),
            until: None,
            from_hold: from_hold.then(|| hold.parse().expect("an identifier")),
        };
        let said = |left: &[&str], unread: &[&str], from_hold: bool| {
            let paths = |named: &[&str]| named.iter().map(PathBuf::from).collect();
            let error = DecideError::Store(StoreError::WriteLeft {
                path: "project/records/alice.jsonl".into(),
                source: std::io::Error::other("the disk is full"),
                left: paths(left),
                changed: Vec::new(),
                unread: paths(unread),
            });
            walk::left_by(
                &error,
                &raise(from_hold),
                Path::new("project/records"),
                Path::new("project"),
                "alice",
            )
            .expect("something was left")
        };
        let log = "project/records/alice.jsonl";
        let review = "inka review --path project --as alice";

        // The source was put back and the record file was left, as written
        // or unread: the release may be in it. The hold is not said to
        // stand, and a retry is not offered before a look.
        for told in [said(&[log], &[], true), said(&[], &[log], true)] {
            assert_eq!(
                told,
                format!(
                    "note: the source was put back, and the defeater `leaf_is_assumed` is not \
                     in it; a record file is among the files named above, so the records of \
                     this operation may be in the store: see with `{review} --list` whether the \
                     hold {hold} it was to be written from is still in force before trying \
                     again; if it was released, place a hold on `leaf` again with its reason, \
                     `{review} leaf --hold --comment <why>`, since the defeater that was to \
                     take its place is not there"
                )
            );
            assert!(!told.contains("stands"), "{told}");
        }
        // For a defeater that was raised, the record that may be there is
        // its hold, on a node that is not.
        assert!(
            said(&[log], &[], false).ends_with(
                "whether a hold was recorded for `leaf_is_assumed`: it would be a hold without \
                 a target, to be released, before the defeater is raised again"
            ),
            "{}",
            said(&[log], &[], false)
        );
        // The source left too: nothing is said of where its records are.
        let both = said(&["project/argument/arg.inka", log], &[], true);
        assert!(
            both.starts_with(
                "note: the source was left as this write made it, with the defeater \
                 `leaf_is_assumed` in it and its records may or may not be in the store. "
            ),
            "{both}"
        );
    }

    #[test]
    fn the_commands_of_the_note_name_the_project_and_never_release_first() {
        use inka_core::records::StoreError;

        let hold = format!("sha256:{}", "a".repeat(64));
        let raise = core_review::Raise {
            on: "leaf".to_owned(),
            id: "leaf_is_assumed".to_owned(),
            description: "text".to_owned(),
            until: None,
            from_hold: Some(hold.parse().expect("an identifier")),
        };
        let store = Path::new("my project/records");
        let said = |left: &[&str], unread: &[&str]| {
            let paths = |named: &[&str]| named.iter().map(PathBuf::from).collect();
            let error = DecideError::Store(StoreError::WriteLeft {
                path: "my project/records/alice.jsonl".into(),
                source: std::io::Error::other("the disk is full"),
                left: paths(left),
                changed: Vec::new(),
                unread: paths(unread),
            });
            walk::left_by(&error, &raise, store, Path::new("my project"), "alice")
                .expect("something was left")
        };
        let source = "my project/argument/arg.inka";

        // A project whose path has a space in it is named in quotes, as the
        // shell of the platform takes one word.
        let at = if cfg!(windows) {
            "\"my project\""
        } else {
            "'my project'"
        };
        for told in [said(&[source], &[]), said(&[], &[source])] {
            // In every command.
            assert!(
                told.contains(&format!("`inka review --path {at} --as alice --list`")),
                "{told}"
            );
            assert!(told.contains(&format!("`inka check {at}`")), "{told}");
            assert_eq!(
                told.matches("inka review").count(),
                told.matches(&format!("inka review --path {at} --as alice"))
                    .count(),
                "{told}"
            );
            // A release is never told without its condition before it.
            let (before, _) = told.split_once("--release").expect("the command");
            assert!(before.contains("only once a hold is in force"), "{told}");
        }
    }

    // --- What the reading in hand says before a record is made --------------------

    /// As [`run_session`], with `--all` when `all`.
    fn session_at(
        approver: &str,
        dir: &Path,
        all: bool,
        answers: &str,
        now: &mut dyn FnMut() -> Timestamp,
    ) -> (Outcome, String, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            action: Action::Interactive { all },
            choice: QueueChoice::default(),
            verbose: false,
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        )
    }

    /// Sets the current phase of the project at `dir`, whose phases become
    /// `M0` and `M1`.
    fn in_phase(dir: &Path, current: &str) {
        phases(dir, &["M0", "M1"], current);
    }

    const THREE: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: branch\n}\n\n\
                         structure branch {\n    ```\n    the branch claim\n    ```\n    supporters: leaf\n}\n\n\
                         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";

    #[cfg(unix)]
    #[test]
    fn a_write_that_fails_part_way_fails_that_decision_and_no_later_one() {
        use std::os::unix::fs::PermissionsExt;

        // Arrange: a project whose views can be stored and
        // whose records cannot be written, until the second decision.
        let dir = project_with(THREE);
        let store = dir.path().join("records");
        fs::create_dir_all(store.join("views")).expect("the directories create");
        let lock = |locked: bool| {
            let mode = if locked { 0o555 } else { 0o755 };
            fs::set_permissions(&store, fs::Permissions::from_mode(mode)).expect("permissions set");
        };
        lock(true);
        if fs::write(store.join("probe"), "").is_ok() {
            // Whoever runs this may write anywhere, so the write cannot be
            // made to fail this way.
            fs::remove_file(store.join("probe")).expect("the probe is removed");
            lock(false);
            return;
        }
        // The clock is asked once when the session starts, and once for
        // every record it is about to make.
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 3 {
                lock(false);
            }
            tick()
        };

        // Act: accept the leaf, then the branch, then the root.
        let (outcome, transcript, err) = run_session("alice", dir.path(), b"a\na\na\n", &mut now);
        lock(false);

        // Assert: the first decision fails, and says so, and no record
        // names its target. The session goes on, on a reading of its own
        // for each decision: the next two are recorded, and the session
        // still ends as failed.
        assert!(matches!(outcome, Outcome::Failed), "{transcript}{err}");
        assert_eq!(err.matches("error: failed to write").count(), 1, "{err}");
        assert!(!err.contains("changed after it was read"), "{err}");
        assert_eq!(
            transcript.matches("recorded accept of").count(),
            2,
            "{transcript}"
        );
        assert!(
            transcript.ends_with("decisions recorded: 2; targets remaining: 1\n"),
            "{transcript}"
        );
        let records = fs::read_to_string(store.join("alice.jsonl")).expect("the records");
        assert_eq!(records.lines().count(), 2);
        assert!(!records.contains("fiat:leaf"), "{records}");
        // The view of the decision that failed is written before its
        // record, and a write that fails part way is put back: the view is
        // not left in the store, and the error says that nothing was
        // written.
        let views = || fs::read_dir(store.join("views")).expect("lists").count();
        assert_eq!(views(), 2, "the view of the failed decision is put back");
        assert!(err.contains("; nothing was written\n"), "{err}");
        // The store checks, and the leaf is recorded by the next session,
        // which stores its view.
        let checked = records::check(dir.path());
        assert_eq!(checked.errors.len(), 0, "{checked:?}");
        let transcript = walked("alice", dir.path(), "a\n");
        assert!(
            transcript.contains("recorded accept of fiat:leaf"),
            "{transcript}"
        );
        assert_eq!(views(), 3);
    }

    #[test]
    fn a_hold_another_reviewer_places_while_a_target_is_on_screen_is_shown_before_any_accept() {
        // Arrange: while alice has the leaf on screen, with an accept
        // chosen, bob holds it as another process.
        let dir = project_with(CLAIM);
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                record_from_elsewhere(
                    dir.path(),
                    "bob",
                    inka_core::recording::Operation::Hold {
                        target: "leaf".to_owned(),
                        comment: Some("not given".to_owned()),
                    },
                    "2026-11-02T00:00:00Z",
                );
            }
            tick()
        };

        // Act: she accepts the leaf as it was shown; shown it again, she
        // gives no judgement, skips the hold, and leaves.
        let (outcome, transcript, err) =
            run_session("alice", dir.path(), b"a\ns\ns\nq\n", &mut now);

        // Assert: no accept is recorded on a leaf she was not shown as
        // held, and that is no failure. The leaf is shown again, on hold,
        // with bob's hold.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(!err.contains("error:"), "{err}");
        let (before, after) = transcript
            .split_once("showing it again as it reads now\n")
            .unwrap_or_else(|| panic!("the leaf is shown again in:\n{transcript}"));
        assert!(
            before.contains("[1/2] fiat:leaf ── pro ── not accepted"),
            "{transcript}"
        );
        assert!(
            after.contains("[1/2] fiat:leaf ── pro ── on hold"),
            "{transcript}"
        );
        assert!(
            after.contains(" by ? bob in inka review on fiat:leaf: not given\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("recorded accept"), "{transcript}");
        assert!(!dir.path().join("records").join("alice.jsonl").exists());
    }

    #[test]
    fn a_hold_that_fails_the_result_is_asked_about_at_the_start_and_not_again_on_its_node() {
        // Arrange: bob holds the leaf under a root and a branch that are
        // then taken away: the hold is still in force on the leaf, and
        // fails the overall result for the path it lost.
        let dir = project_with(THREE);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        fs::write(
            dir.path().join("argument/arg.inka"),
            "objective top {\n    ```\n    another claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
        )
        .expect("the argument writes");

        // Act: alice skips the hold at the start, accepts the leaf, and
        // skips the root.
        let transcript = walked("alice", dir.path(), "s\na\ns\nq\n");

        // Assert: the hold was asked about once, at the start, with the
        // operations of a hold that fails the result, and not on the leaf.
        // Left in force, it keeps the accept from being recorded.
        assert!(
            transcript.contains("Hold that fails the overall result"),
            "{transcript}"
        );
        assert_eq!(
            transcript.matches("re[l]ease hold").count(),
            1,
            "{transcript}"
        );
        assert!(!transcript.contains(HOLD_PROMPT), "{transcript}");
        assert!(
            transcript.contains("no accept recorded: 1 hold remains on fiat:leaf\n"),
            "{transcript}"
        );
        assert!(!dir.path().join("records").join("alice.jsonl").exists());
    }

    #[test]
    fn a_target_removed_while_its_holds_are_gone_through_gets_no_accept_and_no_failure() {
        // Arrange: bob holds the leaf. While alice, who chose to accept
        // it, is releasing the hold, the leaf is taken out of the argument.
        let dir = project_with(CLAIM);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(
                    dir.path().join("argument/arg.inka"),
                    CLAIM
                        .replace("fiat leaf {", "fiat other {")
                        .replace("supporters: leaf", "supporters: other"),
                )
                .expect("the argument writes");
            }
            tick()
        };

        // Act: accept the leaf, release its hold with a reason; then leave.
        let (outcome, transcript, err) =
            run_session("alice", dir.path(), b"a\nl\nit is given\nq\n", &mut now);

        // Assert: the project is read again, the leaf is found gone, and
        // the accept is not submitted for a target that is not there:
        // nothing failed, and that is said.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(!err.contains("error:"), "{err}");
        assert!(
            transcript.contains("no accept recorded: fiat:leaf is no longer in the argument\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("recorded accept"), "{transcript}");
    }

    #[test]
    fn a_target_blocked_while_its_holds_are_gone_through_keeps_the_release_and_gets_no_accept() {
        // Arrange: the leaf is given until M0, the current phase, and bob
        // holds it. While alice, who chose to accept it, is releasing the
        // hold, the project moves on to M1.
        let dir = project_with(&CLAIM.replace(
            "    taken as given\n    ```\n",
            "    taken as given\n    ```\n    until: M0\n",
        ));
        in_phase(dir.path(), "M0");
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                in_phase(dir.path(), "M1");
            }
            tick()
        };

        // Act: accept the leaf and release its hold with a reason — again
        // when the project is shown to have changed under the first try.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"a\nl\nit is given\nl\nit is given\nq\n",
            &mut now,
        );

        // Assert: the release is recorded and stays. The accept is not
        // submitted for a target whose deadline has passed, which is said
        // and is no failure.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(!err.contains("error:"), "{err}");
        assert_eq!(labels_of(dir.path(), "alice"), ["release"], "{transcript}");
        assert!(
            transcript.contains(
                "no accept recorded: fiat:leaf takes no decision now: acceptances no longer \
                 count: the current phase is past until:M0\n"
            ),
            "{transcript}"
        );
    }

    #[test]
    fn a_target_blocked_for_two_reasons_while_its_holds_are_gone_through_says_both() {
        // Arrange: a bind given until M0, the current phase, whose evidence
        // is imported, and bob holds it. While alice, who chose to accept
        // it, is releasing the hold, the project moves on to M1 and its
        // evidence is taken away.
        let test = "tests/margin.rs::holds";
        let dir = project_with(&format!(
            "objective root {{\n    ```\n    the root claim\n    ```\n    supporters: tested\n}}\n\n\
             bind tested {{\n    ```\n    the margin holds\n    ```\n    test: \"{test}\"\n    until: M0\n}}\n"
        ));
        in_phase(dir.path(), "M0");
        let manifest = dir.path().join("inka.toml");
        let without_evidence = fs::read_to_string(&manifest).expect("the manifest reads");
        fs::write(
            &manifest,
            format!("{without_evidence}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("evidence.json"),
            format!(
                r#"{{"v": 1, "tests": [{{"id": "{test}", "body": "fn holds() {{}}", "executions": [{{"case": "default", "outcome": "pass"}}]}}]}}"#
            ),
        )
        .expect("the evidence writes");
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "tested".to_owned(),
                comment: Some("not shown".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(&manifest, &without_evidence).expect("the manifest writes");
                in_phase(dir.path(), "M1");
            }
            tick()
        };

        // Act: accept the bind and release its hold with a reason — again
        // when the project is shown to have changed under the first try.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"a\nl\nit is given\nl\nit is given\nq\n",
            &mut now,
        );

        // Assert: the release stays, no accept is submitted, and both
        // reasons are said, each on a line of its own.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(!err.contains("error:"), "{err}");
        assert_eq!(labels_of(dir.path(), "alice"), ["release"], "{transcript}");
        assert!(
            transcript.contains(&format!(
                "no accept recorded: bind:tested takes no decision now:\n  acceptances no longer \
                 count: the current phase is past until:M0\n  the project imports no test \
                 evidence: nothing provides `{test}`\n"
            )),
            "{transcript}"
        );
    }

    #[test]
    fn a_pro_side_bind_without_its_evidence_takes_a_hold_or_an_abstain_and_no_accept_in_the_walk() {
        // Arrange: the root rests on a bind whose evidence is not imported.
        let argument = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: shown\n}\n\n\
             bind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::shown\"\n}\n";
        let dir = project_with(argument);

        // Act: at the bind, try an accept and a dismissal, then place a
        // hold, and leave.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"a\ni\nh\nnot shown yet\nq\n",
            &mut tick,
        );

        // Assert: neither an accept nor a dismissal is offered or taken;
        // the hold is recorded.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains("bind:shown ── pro ── not accepted ── evidence not there"),
            "{transcript}"
        );
        assert!(
            transcript.contains("place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit > "),
            "{transcript}"
        );
        let at_the_bind = transcript
            .split("objective:root")
            .next()
            .expect("the bind comes first");
        assert!(!at_the_bind.contains("[a]ccept"), "{transcript}");
        assert!(!transcript.contains("d[i]smiss"), "{transcript}");
        assert_eq!(
            transcript.matches("please answer h, b, d, s or q").count(),
            2,
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["hold"], "{transcript}");

        // And an abstain, by another reviewer.
        let (outcome, transcript, err) = run_session("bob", dir.path(), b"b\n\nq\n", &mut tick);
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert_eq!(labels_of(dir.path(), "bob"), ["abstain"], "{transcript}");
    }

    #[test]
    fn a_counterclaim_without_its_evidence_is_said_so_and_takes_a_dismissal_in_the_walk() {
        // Arrange: the root is argued against by a bind whose evidence is
        // not imported.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: contrary\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             bind contrary {\n    ```\n    a test shows the contrary\n    ```\n    test: \"t::contrary\"\n}\n",
        );

        // Act: the session registers it, with a hold of alice's own; skip
        // the leaf; then, at the bind, change the decision to a dismissal,
        // with a reason, and leave.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"s\nc\ni\nthe evidence cannot be gathered\nq\n",
            &mut tick,
        );

        // Assert: the header says its evidence is not there, and why; the
        // judgements offered are those it takes, with d[i]smiss; the
        // dismissal is recorded after the registration hold.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains("bind:contrary ── con ── on hold ── evidence not there"),
            "{transcript}"
        );
        assert!(
            transcript.contains(
                "   the project imports no test evidence: nothing provides `t::contrary`\n"
            ),
            "{transcript}"
        );
        assert!(
            transcript
                .contains("place [h]old  a[b]stain  d[i]smiss  answer [d]efeater  [s]kip  [q]uit"),
            "{transcript}"
        );
        assert!(!transcript.contains("[r]esolved"), "{transcript}");
        assert_eq!(
            labels_of(dir.path(), "alice"),
            ["hold", "dismiss"],
            "{transcript}"
        );
    }

    /// The root rests on `left` and `right`; `left` on `leaf`, `right` on
    /// `other` and, when `twin`, on a fiat of the same text as `leaf`.
    fn halves(twin: bool) -> String {
        let right = if twin { "other, twin" } else { "other" };
        let mut text = format!(
            "objective root {{\n    ```\n    the claim\n    ```\n    supporters: left, right\n}}\n\n\
             structure left {{\n    ```\n    the left half\n    ```\n    supporters: leaf\n}}\n\n\
             structure right {{\n    ```\n    the right half\n    ```\n    supporters: {right}\n}}\n\n\
             fiat leaf {{\n    ```\n    taken as given\n    ```\n}}\n\n\
             fiat other {{\n    ```\n    something else\n    ```\n}}\n"
        );
        if twin {
            text.push_str("\nfiat twin {\n    ```\n    taken as given\n    ```\n}\n");
        }
        text
    }

    /// Runs one decision given on the command line, as `approver`.
    fn run_single(approver: &str, dir: &Path, decision: Decision) -> (Outcome, String, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Single { decision },
        };
        let mut input = Cursor::new(Vec::new());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        )
    }

    /// The identifier of each record of `approver` in `dir`.
    fn ids_of(dir: &Path, approver: &str) -> Vec<String> {
        fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
            .unwrap_or_default()
            .lines()
            .map(|line| {
                serde_json::from_str::<inka_core::record::node::Record>(line)
                    .expect("a record")
                    .id()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn a_twin_a_hold_does_not_reach_is_told_by_check_covered_by_a_session_and_outlives_the_release()
    {
        // Arrange: bob's hold on the leaf, then a twin of the leaf written
        // under `right`.
        let dir = project_with(&halves(false));
        let (outcome, said, err) = run_single(
            "bob",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
        );
        assert!(matches!(outcome, Outcome::Ok), "{said}{err}");
        let hold = ids_of(dir.path(), "bob").remove(0);
        fs::write(dir.path().join("argument/arg.inka"), halves(true)).expect("writes");

        // Act & Assert: `inka check` tells of the place, and fails.
        let (passes, said) = checked(dir.path());
        assert!(!passes, "{said}");
        assert!(
            said.contains(&format!(
                "hold {hold} does not cover `fiat:twin` under `structure:right`: no hold names it \
                 there; start `inka review` to cover it"
            )),
            "{said}"
        );

        // Act: a session of carol's starts, and is left at once.
        let (outcome, transcript, err) = run_session("carol", dir.path(), b"q\n", &mut tick);

        // Assert: it covered the place with a hold of carol's, said so, and
        // the project checks.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.starts_with(&format!(
                "covered fiat:twin under structure:right for hold {hold}: recorded a hold on it in \
                 records/carol.jsonl\n"
            )),
            "{transcript}"
        );
        let cover = ids_of(dir.path(), "carol").remove(0);
        assert_eq!(
            records_of(dir.path(), "carol")[0]["comment"],
            format!("covers {hold} on structure:right")
        );
        let (passes, said) = checked(dir.path());
        assert!(passes, "{said}");

        // Act: bob releases his hold.
        let (outcome, said, err) = run_single(
            "bob",
            dir.path(),
            Decision::Release {
                hold: hold.clone(),
                comment: Some("it is given now".to_owned()),
            },
        );

        // Assert: carol's hold remains, and the review says so.
        assert!(matches!(outcome, Outcome::Ok), "{said}{err}");
        assert!(
            said.contains(&format!(
                "hold {cover} by ? carol in inka review remains on fiat:twin: it was placed to cover the released \
                 hold on structure:right, and is released on its own\n"
            )),
            "{said}"
        );
    }

    #[test]
    fn a_covering_hold_that_stands_on_no_node_is_still_said_to_remain_after_the_release() {
        // Arrange: bob's hold on the leaf, a twin under `right`, and carol's
        // session covering it.
        let dir = project_with(&halves(false));
        run_single(
            "bob",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
        );
        let hold = ids_of(dir.path(), "bob").remove(0);
        fs::write(dir.path().join("argument/arg.inka"), halves(true)).expect("writes");
        run_session("carol", dir.path(), b"q\n", &mut tick);
        let cover = ids_of(dir.path(), "carol").remove(0);

        // The argument is rewritten: the root is renamed, and neither node
        // of the text is left, nor any node that listed one. Carol's hold
        // stands on no node: it fails the overall result.
        fs::write(
            dir.path().join("argument/arg.inka"),
            "objective top {\n    ```\n    the claim\n    ```\n    supporters: other\n}\n\n\
             fiat other {\n    ```\n    something else\n    ```\n}\n",
        )
        .expect("writes");

        // Act: bob releases his hold.
        let (outcome, said, err) = run_single(
            "bob",
            dir.path(),
            Decision::Release {
                hold: hold.clone(),
                comment: Some("it is given now".to_owned()),
            },
        );

        // Assert: carol's hold is said to remain, once.
        assert!(matches!(outcome, Outcome::Ok), "{said}{err}");
        let line = format!(
            "hold {cover} by ? carol in inka review remains on fiat:twin: it was placed to cover the released hold \
             on structure:right, and is released on its own\n"
        );
        assert_eq!(said.matches(&line).count(), 1, "{said}");
    }

    #[test]
    fn the_registrations_written_at_the_start_are_said_when_the_covering_then_fails() {
        // Arrange: the registration writes and says one line; the covering
        // fails.
        let mut steps = Vec::new();

        // Act
        let failed = walk::started(|operation| {
            steps.push(format!("{operation:?}"));
            match operation {
                inka_core::review::Operation::Register => {
                    Ok(vec!["registered fiat:doubt from source".to_owned()])
                }
                _ => Err("the store changed".to_owned()),
            }
        })
        .expect_err("the covering fails");

        // Assert: both steps were taken, in order, and what the first wrote
        // is kept, with the step that failed and why.
        assert_eq!(steps, ["Register", "Cover"]);
        assert_eq!(failed.done, ["registered fiat:doubt from source"]);
        assert_eq!(failed.step, walk::StartStep::Covering);
        assert_eq!(
            failed.to_string(),
            "the places a hold does not reach are not covered: the store changed"
        );

        // A registration that fails takes no further step and says nothing
        // more than before.
        let mut covered = false;
        let failed = walk::started(|operation| {
            if matches!(operation, inka_core::review::Operation::Register) {
                return Err("the project does not check".to_owned());
            }
            covered = true;
            Ok(Vec::<String>::new())
        })
        .expect_err("the registration fails");
        assert!(!covered);
        assert_eq!(failed.done, [] as [String; 0]);
        assert_eq!(failed.to_string(), "the project does not check");
    }

    #[test]
    fn a_held_node_edited_and_moved_is_told_by_check_and_covered_by_a_session() {
        // Arrange: bob's hold on the leaf; then the leaf is edited and moved
        // from `left` to `right`.
        let dir = project_with(&halves(false));
        run_single(
            "bob",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
        );
        let hold = ids_of(dir.path(), "bob").remove(0);
        fs::write(
            dir.path().join("argument/arg.inka"),
            halves(false)
                .replace("taken as given", "taken as given, edited")
                .replace("supporters: leaf", "supporters: other")
                .replace(
                    "supporters: other\n}\n\nfiat leaf",
                    "supporters: other, leaf\n}\n\nfiat leaf",
                ),
        )
        .expect("writes");

        // Act & Assert: `inka check` tells of the place, in the words of a
        // twin's, and fails.
        let (passes, said) = checked(dir.path());
        assert!(!passes, "{said}");
        assert!(
            said.contains(&format!(
                "hold {hold} does not cover `fiat:leaf` under `structure:right`: no hold names it \
                 there; start `inka review` to cover it"
            )),
            "{said}"
        );

        // Act: a session of carol's starts, and is left at once.
        let (outcome, transcript, err) = run_session("carol", dir.path(), b"q\n", &mut tick);

        // Assert: it covered the place, said so, and the project checks.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.starts_with(&format!(
                "covered fiat:leaf under structure:right for hold {hold}: recorded a hold on it in \
                 records/carol.jsonl\n"
            )),
            "{transcript}"
        );
        let (passes, said) = checked(dir.path());
        assert!(passes, "{said}");
    }

    #[test]
    fn a_place_whose_held_text_is_not_stored_is_told_by_check_with_what_a_person_can_do() {
        // Arrange: bob's hold on the leaf; the leaf edited and moved under
        // `right`; and the stored view of the text bob held taken away.
        let dir = project_with(&halves(false));
        run_single(
            "bob",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
        );
        let hold = ids_of(dir.path(), "bob").remove(0);
        let hash = records_of(dir.path(), "bob")[0]["view_hash"]
            .as_str()
            .expect("a hash")
            .to_owned();
        let hex = hash.rsplit(':').next().expect("a digest");
        fs::remove_file(dir.path().join(format!("records/views/{hex}.json"))).expect("removes");
        fs::write(
            dir.path().join("argument/arg.inka"),
            halves(false)
                .replace("taken as given", "taken as given, edited")
                .replace("supporters: leaf", "supporters: other")
                .replace(
                    "supporters: other\n}\n\nfiat leaf",
                    "supporters: other, leaf\n}\n\nfiat leaf",
                ),
        )
        .expect("writes");

        // Act & Assert: `inka check` fails, and says what a person can do,
        // not that a session covers it.
        let (passes, said) = checked(dir.path());
        assert!(!passes, "{said}");
        assert!(
            said.contains(&format!(
                "hold {hold} does not cover `fiat:leaf` under `structure:right`: no hold names it \
                 there, and the text it was placed on is not stored; restore that stored view, or \
                 release the hold"
            )),
            "{said}"
        );
        assert!(!said.contains("to cover it"), "{said}");

        // And a session writes nothing for it.
        let (outcome, transcript, err) = run_session("carol", dir.path(), b"q\n", &mut tick);
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(!transcript.contains("covered fiat:leaf"), "{transcript}");
        assert!(records_of(dir.path(), "carol").is_empty(), "{transcript}");
    }

    #[test]
    fn with_all_a_target_that_becomes_blocked_during_the_session_is_not_offered() {
        // Arrange: a fiat given until M0, the current phase. While alice
        // accepts the leaf before it, the project moves on to M1.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        leaf,\n        old\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat old {\n    ```\n    given until the first phase\n    ```\n    until: M0\n}\n",
        );
        in_phase(dir.path(), "M0");
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                in_phase(dir.path(), "M1");
            }
            tick()
        };

        // Act: accept the leaf, and again as it is shown again; skip
        // whatever follows.
        let (outcome, transcript, err) =
            session_at("alice", dir.path(), true, "a\na\ns\ns\ns\n", &mut now);

        // Assert: the expired fiat, which was a target when the walk
        // started, is settled and not shown for a judgement.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains("recorded accept of fiat:leaf"),
            "{transcript}"
        );
        assert!(!transcript.contains("] fiat:old ──"), "{transcript}");
        assert!(
            transcript.contains("fiat:old needs no decision any more\n"),
            "{transcript}"
        );
        assert!(transcript.contains("] objective:root ──"), "{transcript}");
    }

    #[test]
    fn the_summary_counts_the_targets_the_last_reading_leaves_to_decide() {
        // Arrange: alice has accepted `kept`. In her next session, while
        // she accepts `leaf`, the text of `kept` is edited: it is stale,
        // and was not a target of this walk.
        let argued = "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        kept,\n        leaf\n}\n\n\
                      fiat kept {\n    ```\n    kept as given\n    ```\n}\n\n\
                      fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";
        let dir = project_with(argued);
        let first = walked("alice", dir.path(), "a\nq\n");
        assert!(first.contains("recorded accept of fiat:kept"), "{first}");
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(
                    dir.path().join("argument/arg.inka"),
                    argued.replace("kept as given", "kept as given, more or less"),
                )
                .expect("the argument writes");
            }
            tick()
        };

        // Act: accept the leaf, and again as it is shown again; skip the
        // root.
        let (outcome, transcript, err) = run_session("alice", dir.path(), b"a\na\ns\n", &mut now);

        // Assert: two targets are left to decide — the root, which was
        // walked, and `kept`, which was not.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(!transcript.contains("] fiat:kept ──"), "{transcript}");
        assert!(
            transcript.ends_with("decisions recorded: 1; targets remaining: 2\n"),
            "{transcript}"
        );
    }

    #[test]
    fn a_difference_of_the_core_is_printed_line_by_line() {
        use inka_core::lines::line_by_line;

        // An ordinary text is printed as it always was.
        assert_eq!(
            walk::printed(&line_by_line("one\ntwo\nthree\n", "one\n2\nthree\nfour\n")),
            ["  one", "- two", "+ 2", "  three", "+ four"]
        );

        // Two long texts that share nothing are not compared: one line says
        // so.
        let numbered = |count: usize, word: &str| -> String {
            (0..count)
                .map(|line| format!("{word} {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(
            walk::printed(&line_by_line(
                &numbered(2_000, "line"),
                &numbered(3_000, "other")
            )),
            ["  (too long to compare line by line: 2000 lines before, 3000 now)"]
        );
    }

    #[test]
    fn a_counterclaim_is_walked_before_the_node_it_argues_against() {
        // Arrange: the root lists a supporter and a counterclaim.
        let dir = project_with(ARGUED);
        let before = |transcript: &str, first: &str, second: &str| {
            let at = |target: &str| {
                transcript
                    .find(&format!("] {target} ──"))
                    .unwrap_or_else(|| panic!("{target} is walked in:\n{transcript}"))
            };
            at(first) < at(second)
        };

        // Act: the queue as it is listed and as it is walked, and every
        // target with `--all`.
        let list = review_list(dir.path());
        let (_, walk, _) = session("alice", dir.path(), false, &"s\n".repeat(8));
        let (_, all, _) = session("alice", dir.path(), true, &"s\n".repeat(8));

        // Assert: leaves first over both lists — the supporter, then the
        // counterclaim, then the root that lists them.
        let listed: Vec<&str> = list
            .lines()
            .map(str::trim)
            .filter(|line| line.contains(':') && !line.contains(' '))
            .collect();
        assert_eq!(
            listed,
            ["fiat:leaf", "fiat:doubt", "objective:root"],
            "{list}"
        );
        for transcript in [&walk, &all] {
            assert!(
                before(transcript, "fiat:leaf", "fiat:doubt"),
                "{transcript}"
            );
            assert!(
                before(transcript, "fiat:doubt", "objective:root"),
                "{transcript}"
            );
        }
        assert!(walk.contains("[2/3] fiat:doubt"), "{walk}");
        assert!(all.contains("[2/3] fiat:doubt"), "{all}");
    }

    /// What `inka review --list` prints for `dir`.
    fn review_list(dir: &Path) -> String {
        let request = Request {
            approver: "alice".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::List,
        };
        let mut input = Cursor::new(Vec::new());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: false,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(dir, &request, session, &mut out, &mut err, false).expect("writing to vecs succeeds");
        String::from_utf8(out).expect("UTF-8")
    }

    #[test]
    fn a_hold_that_arrives_while_the_holds_of_a_node_are_gone_through_is_asked_about_too() {
        // Arrange: bob holds the leaf. While alice, who chose to accept it,
        // releases his hold, carol places one of her own.
        let dir = project_with(CLAIM);
        let hold = |approver: &str, comment: &str, instant: &str| {
            record_from_elsewhere(
                dir.path(),
                approver,
                inka_core::recording::Operation::Hold {
                    target: "leaf".to_owned(),
                    comment: Some(comment.to_owned()),
                },
                instant,
            );
        };
        hold("bob", "not given", "2026-11-02T00:00:00Z");
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                hold("carol", "not shown either", "2026-11-02T00:00:01Z");
            }
            tick()
        };

        // Act: accept the leaf; release bob's hold, and again on the
        // project as it reads now; skip what follows, and leave.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"a\nl\nit is given\nl\nit is given\ns\nq\n",
            &mut now,
        );

        // Assert: carol's hold, which was not there when the holds of the
        // leaf were first listed, is shown and takes its choices; left in
        // force, it keeps the accept from being recorded.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert_eq!(labels_of(dir.path(), "alice"), ["release"], "{transcript}");
        assert!(
            transcript.contains(" by ? carol in inka review on fiat:leaf: not shown either\n"),
            "{transcript}"
        );
        assert_eq!(transcript.matches(HOLD_PROMPT).count(), 3, "{transcript}");
        assert!(
            transcript.contains("no accept recorded: 1 hold remains on fiat:leaf\n"),
            "{transcript}"
        );
    }

    #[test]
    fn a_hold_placed_on_a_text_that_stands_in_two_places_is_two_holds_and_neither_is_asked_about() {
        // Arrange: `first` and `second` say the same thing, under two
        // roots.
        let dir = project_with(
            "objective p {\n    ```\n    the first claim\n    ```\n    supporters: first\n}\n\n\
             objective q {\n    ```\n    the second claim\n    ```\n    supporters: second\n}\n\n\
             fiat first {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat second {\n    ```\n    taken as given\n    ```\n}\n",
        );

        // Act: alice places a hold on `first`, and skips what follows.
        let transcript = walked(
            "alice",
            dir.path(),
            &format!("h\nnot given\n{}", "s\n".repeat(6)),
        );

        // Assert: a hold for each place, which is said; both are hers and
        // just placed, so neither is shown to her as one that was there —
        // on `first`, or on `second` when the walk comes to it.
        assert!(
            transcript.contains(
                "recorded hold of fiat:first\nrecorded hold of fiat:second\nrecorded 2 holds, \
                 one for each place this text stands\n"
            ),
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["hold", "hold"]);
        assert!(!transcript.contains(HOLD_PROMPT), "{transcript}");

        // Another reviewer is shown the two on either node, and each takes
        // its own release.
        let bob = walked(
            "bob",
            dir.path(),
            "s\nl\ngiven after all\nl\ngiven after all\nq\n",
        );
        assert_eq!(bob.matches("  hold sha256:").count(), 2, "{bob}");
        assert_eq!(labels_of(dir.path(), "bob"), ["release", "release"]);
    }

    #[test]
    fn the_whole_subtree_of_a_counterclaim_comes_before_the_node_it_argues_against() {
        // Arrange: the root lists a supporter and a counterclaim, and the
        // counterclaim an answer.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    too wide\n    ```\n    defeaters: answer\n}\n\n\
             fiat answer {\n    ```\n    as wide as the evidence\n    ```\n}\n",
        );

        // Act
        let list = review_list(dir.path());

        // Assert: leaves first over both lists.
        let listed: Vec<&str> = list
            .lines()
            .map(str::trim)
            .filter(|line| line.contains(':') && !line.contains(' '))
            .collect();
        assert_eq!(
            listed,
            ["fiat:leaf", "fiat:answer", "fiat:doubt", "objective:root"],
            "{list}"
        );
    }

    #[test]
    fn a_defeater_raised_in_a_walk_of_every_target_is_walked_next() {
        // Arrange
        let dir = project_with(CLAIM);

        // Act: with `--all`, alice raises a defeater on the leaf; the leaf
        // is shown again, and she skips it and what follows.
        let (outcome, transcript, err) = session(
            "alice",
            dir.path(),
            true,
            &format!(
                "d\nleaf_is_assumed\nnothing shows it\n\n\n{}",
                "s\n".repeat(8)
            ),
        );

        // Assert: the new defeater, which was no target when the walk
        // started, is walked after the leaf and before the root.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        let at = |target: &str| {
            transcript
                .rfind(&format!("] {target} ──"))
                .unwrap_or_else(|| panic!("{target} is walked in:\n{transcript}"))
        };
        assert!(at("fiat:leaf") < at("fiat:leaf_is_assumed"), "{transcript}");
        assert!(
            at("fiat:leaf_is_assumed") < at("objective:root"),
            "{transcript}"
        );
        assert_eq!(
            transcript.matches("] fiat:leaf_is_assumed ──").count(),
            1,
            "{transcript}"
        );
    }

    #[test]
    fn a_hold_whose_comment_has_the_marker_of_a_value_is_not_turned_into_a_defeater_by_default() {
        // Arrange: bob holds the leaf with a comment that an argument would
        // read as naming a value.
        let dir = project_with(CLAIM);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("the {$mass} is not shown".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );

        // Act: alice turns the hold into a defeater and types no text.
        let transcript = walked("alice", dir.path(), "s\nt\nleaf_is_assumed\n\nq\n");

        // Assert: the comment is not offered as the text, which is said;
        // with none typed, no defeater is written, and the hold stands.
        assert!(
            transcript.contains(
                "the comment of the hold has `{$`, which the text of a block reads as the name \
                 of a value: it is not taken as the text of the defeater; type the text\n"
            ),
            "{transcript}"
        );
        assert!(
            transcript.contains("text (an empty line ends it)\n"),
            "{transcript}"
        );
        assert!(
            transcript.contains("no text given; skipped\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("wrote defeater"), "{transcript}");
        assert_eq!(
            fs::read_to_string(dir.path().join("argument/arg.inka")).expect("the source reads"),
            CLAIM
        );
        assert_eq!(holders_of(dir.path(), "leaf").len(), 1);

        // Typed, the text is written as typed.
        let transcript = walked(
            "alice",
            dir.path(),
            "s\nt\nleaf_is_assumed\nthe mass is not shown\n\n\nq\n",
        );
        assert!(
            transcript.contains("wrote defeater fiat:leaf_is_assumed on fiat:leaf\n"),
            "{transcript}"
        );
    }

    /// Answers read a line at a time, with something done when the line of
    /// a given number, counted from the first, is about to be read: what
    /// another process does while a prompt is on screen.
    struct Stepped<'h> {
        lines: VecDeque<Vec<u8>>,
        line: Vec<u8>,
        read: usize,
        at: usize,
        then: Option<Box<dyn FnOnce() + 'h>>,
    }

    impl<'h> Stepped<'h> {
        fn new(answers: &str, at: usize, then: impl FnOnce() + 'h) -> Self {
            Self {
                lines: answers
                    .split_inclusive('\n')
                    .map(|line| line.as_bytes().to_owned())
                    .collect(),
                line: Vec::new(),
                read: 0,
                at,
                then: Some(Box::new(then)),
            }
        }
    }

    impl io::Read for Stepped<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let available = io::BufRead::fill_buf(self)?;
            let count = available.len().min(buffer.len());
            buffer[..count].copy_from_slice(&available[..count]);
            io::BufRead::consume(self, count);
            Ok(count)
        }
    }

    impl io::BufRead for Stepped<'_> {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if self.line.is_empty()
                && let Some(next) = self.lines.pop_front()
            {
                self.read += 1;
                if self.read == self.at
                    && let Some(then) = self.then.take()
                {
                    then();
                }
                self.line = next;
            }
            Ok(&self.line)
        }

        fn consume(&mut self, count: usize) {
            self.line.drain(..count);
        }
    }

    #[test]
    fn a_hold_released_elsewhere_while_it_is_skipped_does_not_cost_the_accept() {
        // Arrange: bob holds the leaf. While alice, who chose to accept
        // it, has the hold on screen, carol releases it; alice skips it.
        let dir = project_with(CLAIM);
        record_from_elsewhere(
            dir.path(),
            "bob",
            inka_core::recording::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
            "2026-11-02T00:00:00Z",
        );
        let hold = hold_on(dir.path(), "leaf");
        let request = Request {
            approver: "alice".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Interactive { all: false },
        };
        // The second answer is the skip of the hold.
        let mut input = Stepped::new("a\ns\na\nq\n", 2, || {
            record_from_elsewhere(
                dir.path(),
                "carol",
                inka_core::recording::Operation::Release {
                    hold: hold.parse().expect("an identifier"),
                    comment: Some("it is given".to_owned()),
                },
                "2026-11-03T00:00:00Z",
            );
        });
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());

        // Act
        let outcome = run(dir.path(), &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        let transcript = String::from_utf8(out).expect("UTF-8");

        // Assert: nothing was written on the way out, so the project is
        // read once more: the hold is gone, which is said, the leaf is
        // shown again, and her accept is recorded.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}");
        assert!(
            transcript.contains(
                "the holds on fiat:leaf have changed since they were shown: showing it again as \
                 it reads now\n"
            ),
            "{transcript}"
        );
        assert!(!transcript.contains("no accept recorded"), "{transcript}");
        assert!(
            transcript.contains("recorded accept of fiat:leaf\n"),
            "{transcript}"
        );
    }

    #[test]
    fn a_hold_that_comes_to_fail_the_result_during_the_session_is_asked_about_on_its_node() {
        // Arrange: bob and carol hold the leaf, under a branch under the
        // root. While alice releases the first hold, the branch and the
        // root are taken away: both holds lose the path they recorded, and
        // fail the overall result though they are in force on the leaf.
        let dir = project_with(THREE);
        for (approver, instant) in [
            ("bob", "2026-11-02T00:00:00Z"),
            ("carol", "2026-11-02T00:00:01Z"),
        ] {
            record_from_elsewhere(
                dir.path(),
                approver,
                inka_core::recording::Operation::Hold {
                    target: "leaf".to_owned(),
                    comment: Some(format!("not given, says {approver}")),
                },
                instant,
            );
        }
        let mut asked = 0;
        let mut now = || -> Timestamp {
            asked += 1;
            if asked == 2 {
                fs::write(
                    dir.path().join("argument/arg.inka"),
                    "objective top {\n    ```\n    another claim\n    ```\n    supporters: leaf\n}\n\n\
                     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
                )
                .expect("the argument writes");
            }
            tick()
        };

        // Act: accept the leaf; release the first hold, and again on the
        // project as it reads now; skip the second; then leave.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"a\nl\nit is given\nl\nit is given\ns\nq\n",
            &mut now,
        );

        // Assert: neither hold was asked about when the session started,
        // when it failed nothing. Both are asked about on the leaf after
        // the change: one is released, and the other, skipped, keeps the
        // accept from being recorded.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            !transcript.contains("Hold that fails the overall result"),
            "{transcript}"
        );
        assert_eq!(labels_of(dir.path(), "alice"), ["release"], "{transcript}");
        assert!(
            transcript.contains(" by ? carol in inka review on fiat:leaf: not given, says carol\n"),
            "{transcript}"
        );
        assert!(
            transcript.contains("no accept recorded: 1 hold remains on fiat:leaf\n"),
            "{transcript}"
        );
    }

    #[test]
    fn a_deadline_at_a_phase_named_none_is_told_from_no_deadline() {
        // Arrange: a project with a phase named `none`. Alice accepts the
        // leaf, which has no deadline; then it is given one at that phase.
        let dir = project_with(CLAIM);
        phases(dir.path(), &["M0", "none"], "M0");
        walked("alice", dir.path(), "a\nq\n");
        fs::write(
            dir.path().join("argument/arg.inka"),
            CLAIM.replace(
                "    taken as given\n    ```\n",
                "    taken as given\n    ```\n    until: none\n",
            ),
        )
        .expect("the argument writes");

        // Act & Assert: the change is shown; the phase is set in quotes,
        // and the deadline that was not there is not.
        assert_eq!(
            changed_on("alice", dir.path(), "leaf"),
            ["until: was none, is now `none`"]
        );
    }

    #[test]
    fn a_node_a_defeater_was_written_on_is_shown_again_though_nothing_is_left_to_decide_on_it() {
        // Arrange: `one` is argued against by a defeater, and `two` says
        // the same as `one` and is not. Alice has accepted `one`.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        one,\n        two\n}\n\n\
             fiat one {\n    ```\n    taken as given\n    ```\n    defeaters: doubt\n}\n\n\
             fiat doubt {\n    ```\n    nothing shows it\n    ```\n}\n\n\
             fiat two {\n    ```\n    taken as given\n    ```\n}\n",
        );
        record_from_elsewhere(
            dir.path(),
            "alice",
            inka_core::recording::Operation::Accept {
                target: "one".to_owned(),
                comment: None,
                until: None,
            },
            "2026-11-02T00:00:00Z",
        );

        // Act: she passes the doubt and its hold; on `two` she raises a
        // defeater that says what the doubt says. `two` then reads as
        // `one` does, which she has accepted.
        let transcript = walked(
            "alice",
            dir.path(),
            &format!(
                "s\ns\nd\nsecond_doubt\nnothing shows it\n\n\n{}",
                "s\n".repeat(6)
            ),
        );

        // Assert: nothing is left to decide on `two`; it is shown once
        // more all the same, with the defeater in it and her judgement.
        assert!(
            transcript.contains("wrote defeater fiat:second_doubt on fiat:two\n"),
            "{transcript}"
        );
        let (_, after) = transcript
            .split_once("wrote defeater fiat:second_doubt on fiat:two\n")
            .expect("the defeater is written");
        let (_, again) = after
            .split_once("] fiat:two ──")
            .unwrap_or_else(|| panic!("`two` is shown again in:\n{transcript}"));
        assert!(again.contains("second_doubt"), "{transcript}");
        assert!(again.contains("your judgement: accept"), "{transcript}");
        assert!(
            !after.contains("fiat:two needs no decision any more"),
            "{transcript}"
        );
    }

    #[test]
    fn the_hold_a_raise_records_is_not_shown_to_its_reviewer_as_one_that_was_there() {
        // Arrange
        let dir = project_with(CLAIM);

        // Act: with `--all`, alice raises a defeater on the leaf; the walk
        // then comes to the new defeater, which carries the hold the raise
        // recorded. She skips whatever is asked.
        let (outcome, transcript, err) = session(
            "alice",
            dir.path(),
            true,
            &format!(
                "d\nleaf_is_assumed\nnothing shows it\n\n\n{}",
                "s\n".repeat(8)
            ),
        );

        // Assert: the defeater is walked, and her own hold on it, placed a
        // moment ago, is not offered to her for a release or an abstain.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains("] fiat:leaf_is_assumed ──"),
            "{transcript}"
        );
        assert!(!transcript.contains("\n  hold sha256:"), "{transcript}");
        assert!(!transcript.contains(HOLD_PROMPT), "{transcript}");
        assert_eq!(
            holders_of(dir.path(), "leaf_is_assumed"),
            [("alice".to_owned(), "raised in review".to_owned())]
        );
    }

    #[test]
    fn a_phase_the_project_is_past_is_not_offered_for_the_deadline_of_a_new_defeater() {
        // Arrange: a project of two phases that is in the second.
        let dir = project_with(CLAIM);
        in_phase(dir.path(), "M1");

        // Act: alice raises a defeater on the leaf and takes the one phase
        // that is offered.
        let transcript = walked(
            "alice",
            dir.path(),
            "d\nleaf_is_assumed\nnothing shows it\n\n2\n1\nq\n",
        );

        // Assert: the phase that has passed is named as left out, with the
        // reason, and takes no number; the current one is offered.
        assert!(
            transcript.contains(
                "not offered, since the project is past them: `M0`\nuntil: [0] none  [1] M1\n"
            ),
            "{transcript}"
        );
        assert!(
            transcript.contains("please answer a number from 0 to 1\n"),
            "{transcript}"
        );
        assert!(
            transcript.contains("wrote defeater fiat:leaf_is_assumed on fiat:leaf\n"),
            "{transcript}"
        );
        let source =
            fs::read_to_string(dir.path().join("argument/arg.inka")).expect("the source reads");
        assert!(source.contains("    until: M1\n"), "{source}");
    }

    // --- The reviewer's own `until` in the walk (#35) --------------------

    #[test]
    fn in_a_project_with_phases_an_accept_is_given_until_one_with_the_key_u() {
        // Arrange: a project of two phases, in the first.
        let dir = project_with(CLAIM);
        in_phase(dir.path(), "M0");

        // Act: alice accepts the leaf until M1, by its number, and the root
        // with no `until`.
        let transcript = walked("alice", dir.path(), "u\n7\n2\na\n");

        // Assert: the key is offered directly after the accept; the phases
        // from the current one on are offered by number, none first.
        assert!(transcript.contains(LEAF_PROMPT_WITH_PHASES), "{transcript}");
        assert!(
            transcript.contains(
                "until: [0] none  [1] M0  [2] M1\nuntil (a number; none when empty) > \
                 please answer a number from 0 to 2\n"
            ),
            "{transcript}"
        );
        assert!(
            transcript.contains("recorded accept of fiat:leaf until M1\n"),
            "{transcript}"
        );
        assert!(
            transcript.contains("recorded accept of objective:root\n"),
            "{transcript}"
        );
        let records = records_of(dir.path(), "alice");
        assert_eq!(records[0]["label"], "accept", "{records:?}");
        assert_eq!(records[0]["until"], "M1", "{records:?}");
        assert!(records[1]["until"].is_null(), "{records:?}");

        // Act: with `--all`, the judgement is shown with its `until`.
        let (_, again, _) = session("alice", dir.path(), true, "q\n");

        // Assert
        assert!(
            again.contains("  your judgement: accept until M1\n"),
            "{again}"
        );
    }

    #[test]
    fn an_until_left_empty_in_the_walk_records_the_accept_without_one() {
        // Arrange
        let dir = project_with(CLAIM);
        in_phase(dir.path(), "M0");

        // Act: alice asks for an `until` and names none.
        let transcript = walked("alice", dir.path(), "u\n\nq\n");

        // Assert
        assert!(
            transcript.contains("recorded accept of fiat:leaf\n"),
            "{transcript}"
        );
        assert!(records_of(dir.path(), "alice")[0]["until"].is_null());
    }

    #[test]
    fn the_end_of_the_input_at_the_phase_of_an_until_records_no_decision() {
        // Arrange
        let dir = project_with(CLAIM);
        in_phase(dir.path(), "M0");

        // Act: the input ends right after `u`, before a phase is answered.
        let transcript = walked("alice", dir.path(), "u\n");

        // Assert: unlike the empty answer, which is none and records the
        // accept, no answer records nothing, and that is said.
        assert!(
            transcript.contains(
                "until (a number; none when empty) > \nthe input ended; nothing is recorded\n"
            ),
            "{transcript}"
        );
        assert!(!transcript.contains("recorded accept"), "{transcript}");
        assert!(
            transcript.contains("decisions recorded: 0; "),
            "{transcript}"
        );
        assert_eq!(
            records_of(dir.path(), "alice"),
            [] as [serde_json::Value; 0]
        );
    }

    #[test]
    fn a_dismissal_is_given_until_a_phase_in_the_walk_and_still_asks_for_its_reason() {
        // Arrange: the root is argued against by a bind whose evidence is
        // not imported, in a project with phases.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: contrary\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             bind contrary {\n    ```\n    a test shows the contrary\n    ```\n    test: \"t::contrary\"\n}\n",
        );
        in_phase(dir.path(), "M0");

        // Act: the session registers the bind with a hold of alice's own;
        // she skips the leaf, changes her decision on the bind to a
        // dismissal until M1, gives no reason at first, then one, and
        // leaves.
        let (outcome, transcript, err) = run_session(
            "alice",
            dir.path(),
            b"s\nc\nu\n2\n\nthe evidence cannot be gathered before M1\nq\n",
            &mut tick,
        );

        // Assert: the key follows the dismissal; the phase is asked first,
        // then the reason, which is required; the record is a dismiss that
        // carries both, and the line that confirms it names the phase.
        assert!(matches!(outcome, Outcome::Ok), "{transcript}{err}");
        assert!(
            transcript.contains(
                "place [h]old  a[b]stain  d[i]smiss  dismiss [u]ntil a phase  answer [d]efeater  \
                 [s]kip  [q]uit > until: [0] none  [1] M0  [2] M1\n"
            ),
            "{transcript}"
        );
        assert!(
            transcript.contains("a dismissal must say why"),
            "{transcript}"
        );
        assert!(
            transcript.contains("recorded dismiss of bind:contrary until M1\n"),
            "{transcript}"
        );
        assert_eq!(
            labels_of(dir.path(), "alice"),
            ["hold", "dismiss"],
            "{transcript}"
        );
        let dismissal = &records_of(dir.path(), "alice")[1];
        assert_eq!(dismissal["until"], "M1", "{dismissal}");
        assert_eq!(
            dismissal["comment"], "the evidence cannot be gathered before M1",
            "{dismissal}"
        );
    }

    #[test]
    fn a_phase_the_project_is_past_is_not_offered_for_the_until_of_an_accept() {
        // Arrange: a project of two phases that is in the second.
        let dir = project_with(CLAIM);
        in_phase(dir.path(), "M1");

        // Act
        let transcript = walked("alice", dir.path(), "u\n1\nq\n");

        // Assert: only the current phase takes a number.
        assert!(
            transcript.contains("until: [0] none  [1] M1\n"),
            "{transcript}"
        );
        assert_eq!(records_of(dir.path(), "alice")[0]["until"], "M1");
    }

    #[test]
    fn without_phases_the_walk_offers_no_until() {
        // Arrange: a project without a policy has no phases.
        let dir = project_with(CLAIM);

        // Act: the key is not one of those offered.
        let transcript = walked("alice", dir.path(), "u\nq\n");

        // Assert
        assert!(transcript.contains(LEAF_PROMPT), "{transcript}");
        assert!(!transcript.contains("[u]ntil"), "{transcript}");
        assert!(
            transcript.contains("please answer a, h, b, d, s or q\n"),
            "{transcript}"
        );
        assert_eq!(
            records_of(dir.path(), "alice"),
            [] as [serde_json::Value; 0]
        );
    }

    #[test]
    fn a_resolved_is_given_until_a_phase_in_the_walk_as_an_accept_is() {
        // Arrange: a counterclaim with an answer, in a project with phases;
        // its registration is released.
        let dir = project_with(
            "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    too wide\n    ```\n    defeaters: answer\n}\n\n\
             fiat answer {\n    ```\n    as wide as the evidence\n    ```\n}\n",
        );
        in_phase(dir.path(), "M0");
        walked("zoe", dir.path(), "q\n");
        for (id, at) in [
            ("doubt", "2026-11-03T00:00:00Z"),
            ("answer", "2026-11-03T00:00:01Z"),
        ] {
            record_from_elsewhere(
                dir.path(),
                "zoe",
                inka_core::recording::Operation::Release {
                    hold: hold_on(dir.path(), id).parse().expect("an identifier"),
                    comment: Some("registered only".to_owned()),
                },
                at,
            );
        }

        // Act: alice marks the counterclaim resolved until M0.
        let alice = walked("alice", dir.path(), "s\ns\nu\n1\nq\n");

        // Assert
        assert!(
            alice.contains(
                "mark [r]esolved  resolved [u]ntil a phase  [n]ot resolved  a[b]stain  answer \
                 [d]efeater  [s]kip  [q]uit > "
            ),
            "{alice}"
        );
        assert!(
            alice.contains("recorded resolved of fiat:doubt until M0\n"),
            "{alice}"
        );
        let records = records_of(dir.path(), "alice");
        assert_eq!(records[0]["label"], "resolved", "{records:?}");
        assert_eq!(records[0]["until"], "M0", "{records:?}");
    }

    #[test]
    fn the_walk_says_a_record_past_its_own_until_among_the_records_left_out() {
        // Arrange: alice accepts the leaf until M0, and the project moves
        // to M1.
        let dir = project_with(CLAIM);
        in_phase(dir.path(), "M0");
        walked("alice", dir.path(), "u\n1\nq\n");
        in_phase(dir.path(), "M1");

        // Act: with `--verbose`, bob starts a walk and leaves it.
        let (_, transcript, _) = session_saying("bob", dir.path(), true, "q\n");

        // Assert: the record is listed before the first target, with its
        // `until` and the current phase, and the leaf is offered again.
        assert!(
            transcript.starts_with(
                "records left out by the policy: 1\n  accept by ? alice in inka review on leaf: \
                 left out by its own until:M0: the current phase `M1` is past it\n"
            ),
            "{transcript}"
        );
        assert!(transcript.contains("fiat:leaf ── pro ── "), "{transcript}");
    }

    // --- The walk without a policy and under one (#752) ------------------

    /// The manifest of a project that names no policy.
    const NO_POLICY: &str = "[project]\nname = \"review-scenario\"\n\n[values]\nfiles = []\n";

    /// A one-file project holding `argument`, with no policy.
    fn project_without_a_policy(argument: &str) -> tempfile::TempDir {
        let dir = project_with(argument);
        fs::write(dir.path().join("inka.toml"), NO_POLICY).expect("the manifest writes");
        dir
    }

    /// A one-file project holding `argument` under a policy of
    /// `rules`, which `founder` has accepted every part of under no policy:
    /// it is formal as a first version.
    fn project_under(argument: &str, rules: &str) -> tempfile::TempDir {
        use inka_core::recording::{PartOperation, Replaced, apply_on_part};

        let dir = project_with(argument);
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"review-scenario\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("project.inkapolicy"),
            format!("phases {{ M0 }}\ncurrent M0\n\n{rules}"),
        )
        .expect("the policy writes");
        let argument = inka_core::argument::load_argument(dir.path())
            .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
        let policy = argument
            .policy_canonical
            .as_ref()
            .expect("the project has a policy");
        let store = records::store_dir(dir.path());
        let storage = WorkingTree::new(dir.path());
        let founder = Reviewer {
            storage: &storage,
            records_dir: &store,
            approver: "founder",
            phase: &argument.manifest.phases.current,
            policy_canonical: Some(policy),
            frontend: Frontend::Review,
            issuers: Issuers::shipped(),
            device: None,
        };
        for part in &policy.parts {
            let operation = PartOperation::Accept {
                part: part.name.clone(),
                comment: None,
            };
            apply_on_part(&founder, operation, Replaced::None, tick())
                .unwrap_or_else(|error| panic!("founder accepts {}: {error}", part.name));
        }
        dir
    }

    /// As [`session`], with `--verbose` when `verbose`.
    fn session_saying(
        approver: &str,
        dir: &Path,
        verbose: bool,
        answers: &str,
    ) -> (Outcome, String, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose,
            action: Action::Interactive { all: false },
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        )
    }

    #[test]
    fn the_walk_runs_on_a_project_without_a_policy_and_writes_its_records() {
        // Arrange: a project that names no policy.
        let dir = project_without_a_policy(CLAIM);

        // Act: alice accepts both targets.
        let transcript = walked("alice", dir.path(), "a\na\n");

        // Assert: both are recorded, made in the walk; no
        // policy leaves anything out, and nothing is said of one.
        assert!(
            transcript.contains("recorded accept of fiat:leaf\n"),
            "{transcript}"
        );
        assert!(
            transcript.ends_with(
                "recorded accept of objective:root\ndecisions recorded: 2; targets remaining: 0\n"
            ),
            "{transcript}"
        );
        assert!(!transcript.contains("policy"), "{transcript}");
        let records = records_of(dir.path(), "alice");
        assert_eq!(records.len(), 2, "{records:?}");
        for record in &records {
            assert_eq!(record["v"], 3, "{record}");
            assert_eq!(record["label"], "accept", "{record}");
            assert_eq!(record["frontend"], "review", "{record}");
            assert!(record["policy_hash"].is_null(), "{record}");
        }
        assert!(checked(dir.path()).0);
    }

    #[test]
    fn the_walk_under_a_policy_says_the_rules_a_target_does_not_meet_and_the_records_left_out() {
        // Arrange: only signed acceptances count on `leaf`, and bob's is not
        // signed.
        let dir = project_under(CLAIM, "accept leaf {\n    only: signed\n}\n");
        let (outcome, said, err) = run_single(
            "bob",
            dir.path(),
            Decision::Accept {
                target: "leaf".to_owned(),
                comment: None,
                until: None,
            },
        );
        assert!(matches!(outcome, Outcome::Ok), "{said}{err}");
        let not_met = "the acceptances do not meet the rule `accept leaf` of the policy";

        // Act: alice, not signed either, accepts `leaf` and leaves.
        let transcript = walked("alice", dir.path(), "a\nq\n");

        // Assert: the count of the records left out opens the session; the
        // target says under its state the rule it does not meet; the count
        // closes the session, with alice's own acceptance in it.
        assert!(
            transcript.starts_with(&format!(
                "records left out by the policy: 1 (--verbose lists them)\n\n\
                 ── [1/2] fiat:leaf ── pro ── accepted by others ────────────\n   \
                 by ? bob on the command line\n   {not_met}\n"
            )),
            "{transcript}"
        );
        assert!(
            transcript.ends_with(
                "decisions recorded: 1; targets remaining: 2\n\
                 records left out by the policy: 2 (--verbose lists them)\n"
            ),
            "{transcript}"
        );
        // The record names the version of the policy.
        let records = records_of(dir.path(), "alice");
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0]["v"], 3, "{records:?}");
        assert!(
            records[0]["policy_hash"]
                .as_str()
                .is_some_and(|hash| hash.starts_with("sha256:")),
            "{records:?}"
        );

        // Act: carol starts a session with `--verbose` and leaves.
        let (outcome, verbose, err) = session_saying("carol", dir.path(), true, "q\n");

        // Assert: each record left out is listed with the reason, at the
        // start and at the end.
        assert!(matches!(outcome, Outcome::Ok), "{verbose}{err}");
        let list = "records left out by the policy: 2\n  \
                    accept by ? alice in inka review on leaf: left out by the rule `accept leaf` \
                    of the policy: not signed\n  \
                    accept by ? bob on the command line on leaf: left out by the rule `accept \
                    leaf` of the policy: not signed\n";
        assert!(verbose.starts_with(list), "{verbose}");
        assert!(
            verbose.ends_with(&format!(
                "decisions recorded: 0; targets remaining: 2\n{list}"
            )),
            "{verbose}"
        );
    }

    #[test]
    fn the_walk_says_at_its_end_that_the_policy_is_not_accepted() {
        // Arrange: a policy no one has accepted a part of.
        let dir = project_without_a_policy(CLAIM);
        fs::write(
            dir.path().join("inka.toml"),
            format!("{NO_POLICY}\n[policy]\nfile = \"project.inkapolicy\"\n"),
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { M0 }\ncurrent M0\n",
        )
        .expect("the policy writes");

        // Act: alice accepts `leaf` and leaves.
        let transcript = walked("alice", dir.path(), "a\nq\n");

        // Assert: the walk records under the policy in the file, and says
        // after everything else what `inka review --list` says of it.
        let (_, after) = transcript
            .split_once("decisions recorded: 1; targets remaining: 1\n")
            .expect("the session closes");
        assert!(
            after.starts_with("\nthe policy is not accepted: its version sha256:"),
            "{transcript}"
        );
        assert!(review_list(dir.path()).ends_with(after), "{transcript}");
    }

    #[test]
    fn a_hold_that_fails_the_overall_result_is_not_asked_about_again_once_the_reviewer_released_it()
    {
        // Arrange: only signed releases end a hold. bob's hold is on a node
        // that is gone since, with everything that listed it.
        let dir = project_under(CLAIM, "release * {\n    only: signed\n}\n");
        let (outcome, said, err) = run_single(
            "bob",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
        );
        assert!(matches!(outcome, Outcome::Ok), "{said}{err}");
        fs::write(
            dir.path().join("argument/arg.inka"),
            "objective other {\n    ```\n    another claim\n    ```\n    supporters: kept\n}\n\n\
             fiat kept {\n    ```\n    something else\n    ```\n}\n",
        )
        .expect("the argument writes");
        let prompt = "re[l]ease hold  r[e]attach hold  a[b]stain  [s]kip  [q]uit > ";

        // Act: alice, not signed, releases it and leaves; then starts again.
        let first = walked("alice", dir.path(), "l\nthe node is gone\nq\n");
        let second = walked("alice", dir.path(), "q\n");

        // Assert: the release is recorded and does not end the hold, which
        // is said. The second session lists the hold with the rule the
        // releases do not meet, and does not ask about it.
        assert_eq!(first.matches(prompt).count(), 1, "{first}");
        assert!(first.contains("recorded release of sha256:"), "{first}");
        assert!(first.contains("stays in force"), "{first}");
        assert!(!second.contains(prompt), "{second}");
        assert!(
            second.contains("\nHolds that fail the overall result (1)\n"),
            "{second}"
        );
        assert!(
            second.contains("the releases do not meet the rule `release *` of the policy"),
            "{second}"
        );
    }

    #[test]
    fn a_hold_the_hold_rules_of_a_node_leave_out_does_not_keep_an_accept_from_being_recorded() {
        // Arrange: only signed holds stop `leaf`, and bob's is not signed.
        let dir = project_under(CLAIM, "hold leaf {\n    only: signed\n}\n");
        let (outcome, said, err) = run_single(
            "bob",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("not sure".to_owned()),
            },
        );
        assert!(matches!(outcome, Outcome::Ok), "{said}{err}");

        // Act: alice accepts `leaf`, leaves the hold as it is, and leaves.
        let transcript = walked("alice", dir.path(), "a\ns\nq\n");

        // Assert: the hold is shown with the rule that leaves it out, and
        // the acceptance is recorded all the same, as the core takes it.
        assert!(
            transcript.contains("left out by the rule `hold leaf` of the policy"),
            "{transcript}"
        );
        assert!(
            transcript.contains("recorded accept of fiat:leaf\n"),
            "{transcript}"
        );
        assert!(!transcript.contains("no accept recorded"), "{transcript}");
        assert_eq!(labels_of(dir.path(), "alice"), ["accept"]);
    }

    #[test]
    fn a_hold_shown_on_its_own_says_the_release_rule_not_met_and_is_not_asked_again_once_released()
    {
        // Arrange: only signed releases end a hold. bob's hold was recorded
        // while `leaf` carried `#mass`, which it carries no more.
        let dir = project_under(TAGGED, "release * {\n    only: signed\n}\n");
        let (outcome, said, err) = run_single(
            "bob",
            dir.path(),
            Decision::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given".to_owned()),
            },
        );
        assert!(matches!(outcome, Outcome::Ok), "{said}{err}");
        fs::write(
            dir.path().join("argument/arg.inka"),
            TAGGED.replace("fiat leaf #mass #given {", "fiat leaf #given {"),
        )
        .expect("the argument writes");
        let beside = "Hold on a node that is not listed";
        let not_met = "the releases do not meet the rule `release *` of the policy";

        // Act: in the walk narrowed to the tag, alice, not signed, releases
        // the hold; then she and carol each start such a walk.
        let (outcome, first) = tagged("alice", dir.path(), &["mass"], "l\nno longer mass\nq\n");
        let (_, again) = tagged("alice", dir.path(), &["mass"], "q\n");
        let (_, carol) = tagged("carol", dir.path(), &["mass"], "q\n");

        // Assert: the release is recorded and does not end the hold. alice
        // is not asked about it again, and nothing more is written; carol
        // is, and is told under the hold which rule its releases do not
        // meet.
        assert!(matches!(outcome, Outcome::Ok), "{first}");
        assert!(first.contains(beside), "{first}");
        assert!(first.contains("stays in force"), "{first}");
        assert!(!again.contains(beside), "{again}");
        assert_eq!(labels_of(dir.path(), "alice"), ["release"]);
        let (_, shown) = carol.split_once(beside).expect("carol is asked about it");
        assert!(shown.contains(&format!("    {not_met}\n")), "{carol}");
    }
}

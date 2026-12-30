//! `inka review --policy`: the review of the parts of a policy in the
//! terminal (`docs/en/design/cli.md`, Reviewing the policy).
//!
//! Three forms, as the review of the nodes has them: `--list` prints the
//! parts that changed and writes nothing, a part with the flag of a
//! decision records on it, and neither goes through the parts one at a time
//! on a terminal. What is shown is the core's
//! ([`inka_core::policy::review`]), and every record is made by
//! [`apply_on_part`]: this module asks, prints, and decides nothing.
//!
//! Every record on a part names the version the policy in the file
//! replaces, and whoever records states it. `--replaces` states it. Without
//! the flag, the one choice the store puts forward is taken, which the
//! interactive form asks to confirm before anything is written; where the
//! store puts none forward, the interactive form asks, and the other two
//! fail and list the choices. No history is read for it.
//!
//! A role is shown with who each member written as `id(...)` is: the names
//! the signed records carry for the account, and, with `--online`, the name
//! GitHub gives for it now, held against the name in the comment beside the
//! member. The network is used with `--online` only, and before anything is
//! recorded.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use console::measure_text_width;
use inka_core::argument::{Argument, load_argument_with};
use inka_core::hash::ViewHash;
use inka_core::identity::Issuers;
use inka_core::judge::Judge;
use inka_core::policy::accounts::{AccountMember, Answer, Verdict};
use inka_core::policy::effect::{Asked as AskedOf, RuleChange, RuleEffect};
use inka_core::policy::formal::{self, PartHold};
use inka_core::policy::review::{
    self as core_policy, Answered, Choice, PartChange, PartReview, PolicyReview, Proposal,
    ReviewError,
};
use inka_core::record::node::{Frontend, Label, RecordId};
use inka_core::record::part::PartRecord;
use inka_core::recording::{PartOperation, Refusal, Replaced, apply_on_part};
use inka_core::records::{self, Records};
use inka_core::review::{DecideError, Reviewer};
use inka_core::storage::WorkingTree;

use super::single::{HoldName, Named, SHORTEST_PREFIX, hold_name, is_prefix, one_of};
use super::walk::{
    ABSTAIN, ACCEPT, Offer, PLACE_HOLD, QUIT, RELEASE_HOLD, SKIP, choose, offer, printed,
};
use super::{
    Decision, Request, Screen, Session, fail, has_changed, prompt_comment, read_answer,
    write_policy_not_formal,
};
use crate::check::Outcome;
use crate::load::load_project_view_with;

/// The forms of `inka review --policy`.
#[derive(Debug)]
pub enum PolicyForm {
    /// `--list`: print the parts that changed, and write nothing.
    List,
    /// One record on a part, or about a hold on one, given whole on the
    /// command line.
    Single {
        /// The decision; its target is the part.
        decision: Decision,
    },
    /// Go through the parts one at a time on a terminal.
    Interactive {
        /// Every part that changed, those the reviewer has judged among
        /// them: `--all`.
        all: bool,
    },
}

/// Asks GitHub for the login name of the account of a number now: `None`
/// when it knows no such account, and the reason when it gave no answer.
pub(super) type Ask<'a> = &'a dyn Fn(&str) -> Result<Option<String>, String>;

/// What one `inka review --policy` was asked, beside its form.
pub(super) struct Asked<'a> {
    pub(super) project_dir: &'a Path,
    pub(super) request: &'a Request,
    /// The version replaced, as `--replaces` states it.
    pub(super) replaces: Option<&'a str>,
    /// How GitHub is asked who an account is, which `--online` gives;
    /// without it nothing is asked.
    pub(super) ask: Option<Ask<'a>>,
}

impl Asked<'_> {
    /// Asks GitHub about each of the accounts `numbers` that `known` holds
    /// no answer for, and adds what it said to `known`. Nothing is asked
    /// without `--online`.
    fn ask_about(&self, numbers: Vec<String>, known: &mut Vec<Answered>) -> Result<(), String> {
        let Some(ask) = self.ask else {
            return Ok(());
        };
        for number in numbers {
            if known.iter().any(|answer| answer.number == number) {
                continue;
            }
            let name = ask(&number).map_err(|reason| {
                format!(
                    "GitHub cannot be asked who `id(github:{number})` is: {reason}; nothing is \
                     recorded"
                )
            })?;
            known.push(Answered { number, name });
        }
        Ok(())
    }
}

const YES: Offer = offer("", 'y', "es");
const CHANGE: Offer = offer("", 'c', "hange");
const OPEN_EFFECT: Offer = offer("", 'o', "pen effect");

/// What is said when `--replaces` is given and the version in the file is
/// formal: nothing is replaced then, and what was stated is not read.
const REPLACES_NOT_READ: &str = "--replaces is not read: the version in the file is formal, and a \
                                 record on a part of it names that version itself";

/// One reading of the project: the argument and the records of its store,
/// read through one storage. What is shown comes from it, and a record is
/// written only while the project is still what it read.
struct Reading {
    storage: WorkingTree,
    store: PathBuf,
    argument: Argument,
    records: Records,
}

impl Reading {
    /// Reads the records of the project `argument` was read from through
    /// `storage`; a project without a policy is refused in the core's
    /// words.
    fn of(project_dir: &Path, storage: WorkingTree, argument: Argument) -> Result<Self, String> {
        if argument.policy_canonical.is_none() {
            return Err(ReviewError::NoPolicy.to_string());
        }
        let store = records::store_dir(project_dir);
        let records = records::load_with(&store, &storage, Issuers::shipped())
            .map_err(|error| error.to_string())?;
        Ok(Self {
            storage,
            store,
            argument,
            records,
        })
    }

    /// Reads the project again, as a session does after every write it
    /// attempts.
    fn again(project_dir: &Path) -> Result<Self, String> {
        let storage = WorkingTree::new(project_dir);
        let argument = load_argument_with(project_dir, &storage)
            .map_err(|_| "the project no longer checks; run `inka check` to see why".to_owned())?;
        Self::of(project_dir, storage, argument)
    }

    /// The version of the policy in the file.
    fn version(&self) -> ViewHash {
        let policy = self.argument.policy_canonical.as_ref();
        policy.expect("a reading has a policy").version
    }

    fn proposal(&self) -> Result<Proposal, String> {
        core_policy::proposal(&self.argument, &self.records).map_err(|error| error.to_string())
    }

    /// The review of the parts against `replaced`, for the reviewer of
    /// `request`.
    fn review(&self, replaced: Replaced, request: &Request) -> Result<PolicyReview, String> {
        let reviewer = Some(request.reviewing());
        core_policy::review(&self.argument, &self.records, replaced, reviewer)
            .map_err(|error| error.to_string())
    }

    /// The reviewer of `request`, recording through this reading in
    /// `frontend`.
    fn reviewer<'a>(&'a self, request: &'a Request, frontend: Frontend) -> Reviewer<'a> {
        Reviewer {
            storage: &self.storage,
            records_dir: &self.store,
            approver: &request.approver,
            phase: &self.argument.manifest.phases.current,
            policy_canonical: self.argument.policy_canonical.as_ref(),
            frontend,
            issuers: Issuers::shipped(),
            device: request.device.as_ref(),
        }
    }
}

/// Runs `inka review --policy` in the form `form`.
pub(super) fn run(
    asked: &Asked<'_>,
    form: &PolicyForm,
    session: &mut Session<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    if matches!(form, PolicyForm::Interactive { .. }) && !session.input_is_tty {
        return fail(
            "standard input is not a terminal; use --policy --list to see the parts that \
             changed, or the flag of a decision to record one, such as `--policy <part> --accept` \
             or `--policy <part> --hold --comment \"...\"`",
            err,
            color,
        );
    }
    let storage = WorkingTree::new(asked.project_dir);
    let Some(argument) = load_project_view_with(asked.project_dir, &storage, err, color)? else {
        return Ok(Outcome::Failed);
    };
    let read = Reading::of(asked.project_dir, storage, argument);
    let read = read.and_then(|reading| Ok((reading.proposal()?, reading)));
    let (proposal, reading) = match read {
        Ok(read) => read,
        Err(message) => return fail(&message, err, color),
    };
    let lines = match form {
        PolicyForm::List => list(asked, &reading, &proposal, session.screen),
        PolicyForm::Single { decision } => single(asked, &reading, &proposal, decision, session),
        PolicyForm::Interactive { all } => {
            return Parts::start(asked, reading, *all, session, out, err, color).go(&proposal);
        }
    };
    match lines {
        Ok(lines) => {
            for line in lines {
                writeln!(out, "{line}")?;
            }
            Ok(Outcome::Ok)
        }
        Err(message) => fail(&message, err, color),
    }
}

/// The version `named` states as replaced on the command line: `none`, a
/// hash in full, or the first eight or more of the digits of the hash of
/// one stored version only.
///
/// A hash given in full is passed on as it is, and the core says whether
/// it is one of a formal version.
fn stated(named: &str, records: &Records) -> Result<Replaced, String> {
    // The message is an error, written to standard error: no styling.
    let screen = Screen::UNSTYLED;
    if named == "none" {
        return Ok(Replaced::None);
    }
    let digits = named.strip_prefix("sha256:").unwrap_or(named);
    if let Ok(version) = format!("sha256:{digits}").parse::<ViewHash>() {
        return Ok(Replaced::Version(version));
    }
    if !is_prefix(digits) {
        return Err(format!(
            "`{}` does not name a version: --replaces takes `none`, the hash of a version, \
             `sha256:` and 64 hex digits, or the first {SHORTEST_PREFIX} or more of the digits",
            screen.shown(named)
        ));
    }
    let prefix = format!("sha256:{digits}");
    let matching: Vec<ViewHash> = (records.versions().iter())
        .map(|(version, _)| *version)
        .filter(|version| version.to_string().starts_with(&prefix))
        .collect();
    match matching.as_slice() {
        [] => Err(format!(
            "no stored version of the policy has a hash that starts with {digits}"
        )),
        [version] => Ok(Replaced::Version(*version)),
        several => Err(format!(
            "{digits} is the start of the hash of {} stored versions; name one by more digits: {}",
            several.len(),
            several
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The version replaced as a form that does not ask settles it: what
/// `--replaces` states, or else the one choice the store puts forward.
/// With neither, the choices are listed and nothing is chosen. Once the
/// version in the file is formal nothing is replaced, and nothing is asked
/// for.
fn settled(
    replaces: Option<&str>,
    proposal: &Proposal,
    records: &Records,
) -> Result<Replaced, String> {
    if proposal.formal {
        return Ok(Replaced::None);
    }
    if let Some(named) = replaces {
        return stated(named, records);
    }
    let proposed = proposal.proposed.as_ref().and_then(Choice::replaced);
    proposed.ok_or_else(|| {
        let mut choices: Vec<String> = (proposal.candidates.iter())
            .map(|version| format!("--replaces {version}"))
            .collect();
        choices.push(format!("--replaces none ({})", no_version(proposal)));
        format!(
            "the records do not say which version the policy in the file replaces; state it \
             with one of: {}",
            choices.join(", ")
        )
    })
}

/// What replacing no version is, by whether a version is formal.
const fn no_version(proposal: &Proposal) -> &'static str {
    if proposal.any_formal {
        "a restart"
    } else {
        "a first version"
    }
}

/// What `choice` is called after `replaces`.
fn replaced_words(choice: &Choice, proposal: &Proposal) -> String {
    match choice {
        Choice::Version(version) => format!("version {version}"),
        Choice::NoVersion => format!("no version: {}", no_version(proposal)),
    }
}

/// The line that says the version in the file is formal.
fn accepted_line(version: &str) -> String {
    format!("the policy is accepted: version {version} is formal")
}

/// The first line of the list: what the policy in the file replaces, or
/// that it is formal.
fn replaces_line(review: &PolicyReview, proposal: &Proposal) -> String {
    match &review.replaced {
        None => accepted_line(&review.version),
        Some(choice) => format!(
            "the policy in the file, version {}, replaces {}",
            review.version,
            replaced_words(choice, proposal)
        ),
    }
}

/// `inka review --policy --list`: what is replaced, each part that changed,
/// and the holds in force on parts.
fn list(
    asked: &Asked<'_>,
    reading: &Reading,
    proposal: &Proposal,
    screen: Screen,
) -> Result<Vec<String>, String> {
    let replaced = settled(asked.replaces, proposal, &reading.records)?;
    let mut review = reading.review(replaced, asked.request)?;
    let mut answers = Vec::new();
    asked.ask_about(review.asked(), &mut answers)?;
    review.answered(&answers);
    let mut lines = vec![replaces_line(&review, proposal)];
    if review.formal && asked.replaces.is_some() {
        lines.push(REPLACES_NOT_READ.to_owned());
    }
    if !review.formal {
        lines.push(format!("parts that changed: {}", review.parts.len()));
    }
    let total = review.parts.len();
    for (part, place) in review.parts.iter().zip(1..) {
        lines.extend(part_lines(
            part,
            (place, total),
            asked.request.verbose,
            screen,
        ));
    }
    if !review.holds.is_empty() {
        lines.push(String::new());
        lines.push(format!("holds in force on parts: {}", review.holds.len()));
        for hold in &review.holds {
            lines.extend(
                hold_lines(hold, screen)
                    .into_iter()
                    .map(|line| format!("  {line}")),
            );
        }
    }
    Ok(lines)
}

/// A line ruled across the screen that carries `cells`, as the header of a
/// target of the walk is.
fn ruled(cells: &[String], screen: Screen) -> String {
    let rule = screen.dim();
    let bar = rule.apply_to("──").to_string();
    let header = format!("{bar} {} ", cells.join(&format!(" {bar} ")));
    let fill = screen.width.saturating_sub(measure_text_width(&header));
    format!("{header}{}", rule.apply_to("─".repeat(fill)))
}

/// One part that changed, as the list and the session show it: a header
/// with its place, its name, what became of it and whether acceptances are
/// missing; what is missing, and the reviewer's own judgement; the
/// difference of its canonical forms; of a role, who each member written
/// as `id(...)` is; and what it changes, with each node when `opened`.
fn part_lines(
    part: &PartReview,
    (place, total): (usize, usize),
    opened: bool,
    screen: Screen,
) -> Vec<String> {
    let change = match part.change {
        PartChange::Added => "added",
        PartChange::Changed => "changed",
    };
    let acceptances = if part.missing.is_some() {
        "acceptances missing"
    } else {
        "no acceptance missing"
    };
    let header = ruled(
        &[
            format!(
                "[{place}/{total}] {}",
                screen.id().apply_to(screen.shown(&part.part))
            ),
            change.to_owned(),
            acceptances.to_owned(),
        ],
        screen,
    );
    let mut lines = vec![String::new(), header];
    if let Some(missing) = &part.missing {
        lines.push(format!(
            "   {}",
            screen.shown(&formal::missing_part(missing))
        ));
    }
    if let Some(own) = part.own {
        lines.push(format!("   your last judgement on it: {}", own.name()));
    }
    lines.push(String::new());
    lines.extend(
        printed(&part.difference)
            .iter()
            .map(|line| screen.shown(line)),
    );
    if !part.members.is_empty() {
        lines.push(String::new());
        lines.extend((part.members.iter()).map(|member| member_line(member, screen)));
    }
    let effects = effect_lines(part, opened, screen);
    if !effects.is_empty() {
        lines.push(String::new());
        lines.extend(effects);
    }
    lines
}

/// `names`, each quoted, as a sentence lists them.
fn listed(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The word that marks a comment that names another than the account.
const MISMATCH: &str = "MISMATCH";

/// Who the account of `member`, a member of a role written as `id(...)`,
/// is, on one line: the names the signed records carry for it and the one
/// its provider gave, or that nothing is known of it. A comment beside the
/// member that gives another name is a `MISMATCH`, said in words.
fn member_line(member: &AccountMember, screen: Screen) -> String {
    let records = match member.recorded.as_slice() {
        [] => None,
        [_] => Some("from a signed record"),
        _ => Some("from signed records"),
    };
    let said = match member.verdict {
        Verdict::Unknown => {
            let provider = match &member.answer {
                Answer::NoSuchAccount => ", and GitHub knows no such account",
                Answer::NotAsked if member.is_asked() => "; `--online` asks GitHub",
                Answer::NotAsked | Answer::Named { .. } => ", and its provider is not asked",
            };
            format!("nothing is known of this account: no record is signed by it{provider}")
        }
        Verdict::Mismatch => {
            let mut found = Vec::new();
            if records.is_some() {
                found.push(format!(
                    "the signed records name {}",
                    listed(&member.recorded)
                ));
            }
            match &member.answer {
                Answer::Named { name } => found.push(format!("GitHub names `{name}`")),
                Answer::NoSuchAccount => found.push("GitHub knows no such account".to_owned()),
                Answer::NotAsked => {}
            }
            let comment = member.comment.as_deref().unwrap_or_default();
            format!(
                "{MISMATCH}: the comment says `{comment}`, {}",
                found.join(", and ")
            )
        }
        Verdict::Agrees => {
            let mut found = Vec::new();
            if let Some(records) = records {
                found.push(format!("{}, {records}", listed(&member.recorded)));
            }
            match &member.answer {
                Answer::Named { name } => found.push(format!("`{name}`, from GitHub")),
                Answer::NoSuchAccount => found.push("GitHub knows no such account".to_owned()),
                Answer::NotAsked => {}
            }
            found.join("; ")
        }
    };
    // The text is made safe for a terminal before the mark is styled: the
    // escapes of the style are the only ones in the line.
    let account = screen.shown(&format!("{}: ", member.account()));
    let said = screen.shown(&said);
    match said.strip_prefix(MISMATCH) {
        Some(rest) if member.verdict == Verdict::Mismatch => {
            let mark = screen
                .styled(console::Style::new().red().bold())
                .apply_to(MISMATCH);
            format!("{account}{mark}{rest}")
        }
        _ => format!("{account}{said}"),
    }
}

/// What the rules shown with `part` change: for each, how many nodes it
/// selects and of how many the requirement changes, and, `opened`, each of
/// those nodes with the requirement before and after.
fn effect_lines(part: &PartReview, opened: bool, screen: Screen) -> Vec<String> {
    let mut lines = Vec::new();
    for effect in &part.effects {
        let heading = screen.shown(&effect.heading);
        let rule = match effect.change {
            RuleChange::Added | RuleChange::Changed => String::new(),
            RuleChange::Removed => format!("removed rule `{heading}`: "),
            RuleChange::Same => format!("rule `{heading}`, whose text is the same: "),
        };
        // A rule on the parts of the policy selects no node: the parts of
        // its own version it selects are said in their place.
        lines.push(if effect.selects_parts.is_empty() {
            format!(
                "{rule}selects {}; the requirement of {} changes",
                nodes(effect.selects.len()),
                effect.changed.len()
            )
        } else {
            screen.shown(&format!(
                "{rule}selects these parts of its own version: {}",
                effect.selects_parts.join(", ")
            ))
        });
        if opened {
            lines.extend(node_lines(effect, screen));
        }
    }
    lines
}

fn nodes(count: usize) -> String {
    if count == 1 {
        "1 node".to_owned()
    } else {
        format!("{count} nodes")
    }
}

/// Each node whose requirement `effect` changes: its id, its mode and the
/// opening of its description, then what was asked of it and what is.
fn node_lines(effect: &RuleEffect, screen: Screen) -> Vec<String> {
    let mut lines = Vec::new();
    for node in &effect.changed {
        lines.push(screen.shown(&format!(
            "  {} ({}): {}",
            node.id,
            node.mode.name(),
            node.opening
        )));
        lines.extend(asked_lines("before", &node.before, screen));
        lines.extend(asked_lines("after", &node.after, screen));
    }
    lines
}

/// What the rules of one version ask of a node, one rule to a line under
/// `label`: its heading, its requirement, and its filters. No rule is the
/// built-in requirement.
fn asked_lines(label: &str, asked: &[AskedOf], screen: Screen) -> Vec<String> {
    if asked.is_empty() {
        return vec![format!("    {label}: the built-in requirement")];
    }
    asked
        .iter()
        .map(|asked| {
            let require =
                (asked.require.as_ref()).map_or_else(String::new, |require| format!(": {require}"));
            let only = if asked.only.is_empty() {
                String::new()
            } else {
                format!("; only: {}", asked.only.join(", "))
            };
            // `fresh` keeps the records of the current phase of its
            // version: the phase is said, since it is what differs when
            // the text of the rule is the same.
            let fresh = (asked.fresh_in.as_ref())
                .map_or_else(String::new, |phase| format!(" (fresh: of phase {phase})"));
            screen.shown(&format!(
                "    {label}: `{}`{require}{only}{fresh}",
                asked.rule
            ))
        })
        .collect()
}

/// A hold in force on a part: what every front end says of it, and under
/// it the identifier a release names it by.
fn hold_lines(hold: &PartHold, screen: Screen) -> Vec<String> {
    vec![
        screen.shown(&formal::part_hold(hold)),
        format!("  hold {}", screen.shown(&hold.id)),
    ]
}

/// The confirmation of one record on a part: the label and what it is on,
/// then the version it names — the one replaced, none, or, on a part of a
/// formal version, that version itself.
fn recorded_line(record: &PartRecord, file: ViewHash, screen: Screen) -> String {
    let style = screen.styled(match record.label() {
        Label::Hold => console::Style::new().red(),
        Label::Abstain => console::Style::new().dim(),
        _ => console::Style::new().green(),
    });
    let recorded = style.apply_to(format!("recorded {}", record.label().name()));
    let part = screen
        .id()
        .apply_to(screen.shown(&record.part().to_string()));
    let on = match record.re() {
        Some(hold) => format!("{hold} (on {part})"),
        None => part.to_string(),
    };
    let names = match record.policy_version() {
        Some(version) if version == file => {
            format!("on version {version} of the policy, which is formal")
        }
        Some(version) => format!("replacing version {version}"),
        None => "replacing no version".to_owned(),
    };
    format!("{recorded} of {on}, {names}")
}

/// The operation `decision` asks for on a part, or why it is not one.
fn operation_of(decision: &Decision, records: &Records) -> Result<PartOperation, String> {
    let (part, comment) = (String::clone, Option::<String>::clone);
    Ok(match decision {
        Decision::Accept {
            target, comment: c, ..
        } => PartOperation::Accept {
            part: part(target),
            comment: comment(c),
        },
        Decision::Hold { target, comment: c } => PartOperation::Hold {
            part: part(target),
            comment: comment(c),
        },
        Decision::Abstain { target, comment: c } => PartOperation::Abstain {
            part: part(target),
            comment: comment(c),
        },
        Decision::AbstainOn { hold, comment: c } => PartOperation::AbstainOnHold {
            hold: hold_on_a_part(hold, records)?,
            comment: comment(c),
        },
        Decision::Release { hold, comment: c } => PartOperation::Release {
            hold: hold_on_a_part(hold, records)?,
            comment: comment(c),
        },
        Decision::Resolved { .. } | Decision::Dismiss { .. } | Decision::Reattach { .. } => {
            return Err(
                "a part of the policy takes an accept, a hold or an abstain, and a hold on one a \
                 release or an abstain"
                    .to_owned(),
            );
        }
    })
}

/// The identifier of the hold on a part `named` names: in full, or by the
/// first eight or more of its digits among the holds recorded on parts,
/// released ones included, so that the rules say of a released one that it
/// is.
fn hold_on_a_part(named: &str, records: &Records) -> Result<RecordId, String> {
    let digits = match hold_name(named)? {
        HoldName::Full(id) => return Ok(id),
        HoldName::Prefix(digits) => digits,
    };
    let holds: Vec<Named> = (records.on_parts().iter())
        .filter(|record| record.label() == Label::Hold)
        .map(|record| Named {
            id: record.id(),
            by: Judge {
                reviewer: record.reviewer().to_owned(),
                display_name: (record.signer()).map(|signer| signer.display_name().to_owned()),
                frontend: record.frontend(),
            },
            target: record.part().to_string(),
        })
        .collect();
    one_of(digits, &holds)
}

/// Records `decision` on a part, as given whole on the command line, and
/// returns the lines that confirm it.
fn single(
    asked: &Asked<'_>,
    reading: &Reading,
    proposal: &Proposal,
    decision: &Decision,
    session: &mut Session<'_>,
) -> Result<Vec<String>, String> {
    let replaced = settled(asked.replaces, proposal, &reading.records)?;
    let operation = operation_of(decision, &reading.records)?;
    let reviewer = reading.reviewer(asked.request, Frontend::ReviewArgs);
    let record = apply_on_part(&reviewer, operation, replaced, (session.now)())
        .map_err(|error| error.to_string())?;
    let file = format!(
        "{}/{}.jsonl",
        records::RECORDS_DIR,
        records::file_stem(&reading.store, &asked.request.approver)
    );
    let line = recorded_line(&record, reading.version(), session.screen);
    let mut lines = vec![format!("{line} in {file}")];
    if proposal.formal && asked.replaces.is_some() {
        lines.push(REPLACES_NOT_READ.to_owned());
    }
    Ok(lines)
}

/// Where the session goes after a step.
#[derive(PartialEq, Eq)]
enum Flow {
    On,
    Quit,
}

/// What came of trying to record one operation.
enum Tried {
    /// Recorded, or not recorded and said: the next thing is shown.
    Done,
    /// Not recorded: the project is not what was shown, and that was said.
    /// What was on screen is shown again.
    Again,
    /// The project can no longer be reviewed in this session.
    Lost,
}

/// One interactive session over the parts of a policy.
struct Parts<'a, 's, 'i, O, E> {
    asked: &'a Asked<'a>,
    session: &'s mut Session<'i>,
    out: &'a mut O,
    err: &'a mut E,
    color: bool,
    /// The reading the next thing is shown from and recorded on.
    reading: Reading,
    /// The version the policy in the file had when the session started:
    /// what was confirmed as replaced was confirmed for it.
    version: ViewHash,
    /// The version replaced, once it is settled.
    replaced: Replaced,
    all: bool,
    recorded: usize,
    failed: usize,
    /// Set when the project could not be read again, or its policy is
    /// another version: the session ends.
    lost: bool,
    /// The holds this session has placed, by identifier: none of them is
    /// asked about as a hold that was already there.
    placed: HashSet<String>,
    /// What GitHub said of the accounts of the roles walked, asked once
    /// before the first part is shown: empty without `--online`.
    answers: Vec<Answered>,
}

impl<'a, 's, 'i, O: Write, E: Write> Parts<'a, 's, 'i, O, E> {
    fn start(
        asked: &'a Asked<'a>,
        reading: Reading,
        all: bool,
        session: &'s mut Session<'i>,
        out: &'a mut O,
        err: &'a mut E,
        color: bool,
    ) -> Self {
        Self {
            asked,
            session,
            out,
            err,
            color,
            version: reading.version(),
            reading,
            replaced: Replaced::None,
            all,
            recorded: 0,
            failed: 0,
            lost: false,
            placed: HashSet::new(),
            answers: Vec::new(),
        }
    }

    /// The session: the version replaced, the parts that changed, the
    /// holds in force, and what was recorded.
    fn go(mut self, proposal: &Proposal) -> io::Result<Outcome> {
        let flow = if proposal.formal {
            writeln!(self.out, "{}", accepted_line(&proposal.version))?;
            if self.asked.replaces.is_some() {
                writeln!(self.out, "{REPLACES_NOT_READ}")?;
            }
            writeln!(self.out, "no part of the policy has changed")?;
            Flow::On
        } else {
            match self.replaced_version(proposal)? {
                Some(replaced) => {
                    self.replaced = replaced;
                    self.changed_parts()?
                }
                None => Flow::Quit,
            }
        };
        if flow == Flow::On && !self.lost {
            self.holds()?;
        }
        self.end()
    }

    /// Says what failed, and counts it.
    fn failure(&mut self, message: &str) -> io::Result<()> {
        fail(message, self.err, self.color)?;
        self.err.flush()?;
        self.failed += 1;
        Ok(())
    }

    /// The review as the reading in hand has it; `None`, which is said and
    /// ends the session, when it cannot be given.
    fn review(&mut self) -> io::Result<Option<PolicyReview>> {
        match self.reading.review(self.replaced, self.asked.request) {
            Ok(mut review) => {
                review.answered(&self.answers);
                Ok(Some(review))
            }
            Err(message) => {
                self.failure(&message)?;
                self.lost = true;
                Ok(None)
            }
        }
    }

    /// Settles the version replaced before anything is written: what
    /// `--replaces` states or the store puts forward is confirmed, and
    /// where there is neither, the choices are shown at once. `None` when
    /// the reviewer quits, or what was stated names no version.
    fn replaced_version(&mut self, proposal: &Proposal) -> io::Result<Option<Replaced>> {
        let first = match self.asked.replaces {
            Some(named) => match stated(named, &self.reading.records) {
                Ok(Replaced::None) => Some(Choice::NoVersion),
                Ok(Replaced::Version(version)) => Some(Choice::Version(version.to_string())),
                Err(message) => {
                    self.failure(&message)?;
                    return Ok(None);
                }
            },
            None => proposal.proposed.clone(),
        };
        let Some(first) = first else {
            writeln!(
                self.out,
                "the records do not say which version this change replaces"
            )?;
            return self.chosen_version(proposal);
        };
        writeln!(
            self.out,
            "this change replaces {}",
            replaced_words(&first, proposal)
        )?;
        match choose(self.session, self.out, &[YES, CHANGE, QUIT])? {
            'y' => Ok(first.replaced()),
            'c' => self.chosen_version(proposal),
            _ => Ok(None),
        }
    }

    /// Lists the versions the change can be said to replace — each formal
    /// version that has not been replaced, and no version — and takes the
    /// number of one. `None` when the reviewer quits.
    fn chosen_version(&mut self, proposal: &Proposal) -> io::Result<Option<Replaced>> {
        let mut choices: Vec<Choice> = (proposal.candidates.iter())
            .map(|version| Choice::Version(version.clone()))
            .collect();
        choices.push(Choice::NoVersion);
        writeln!(self.out, "the version this change replaces:")?;
        for (choice, number) in choices.iter().zip(1..) {
            writeln!(self.out, "  {number}. {}", replaced_words(choice, proposal))?;
        }
        loop {
            write!(self.out, "number, or [q]uit > ")?;
            self.out.flush()?;
            let Some(answer) = read_answer(self.session)? else {
                writeln!(self.out)?;
                return Ok(None);
            };
            if answer == "q" {
                return Ok(None);
            }
            let chosen = (answer.parse::<usize>().ok())
                .and_then(|number| number.checked_sub(1))
                .and_then(|index| choices.get(index));
            if let Some(chosen) = chosen {
                writeln!(
                    self.out,
                    "this change replaces {}",
                    replaced_words(chosen, proposal)
                )?;
                return Ok(chosen.replaced());
            }
            writeln!(
                self.out,
                "please answer a number from 1 to {}, or q",
                choices.len()
            )?;
        }
    }

    /// Goes through the parts that changed: those the reviewer has not
    /// judged, or all of them with `--all`. Each is shown as the project
    /// reads when its turn comes.
    fn changed_parts(&mut self) -> io::Result<Flow> {
        let Some(review) = self.review()? else {
            return Ok(Flow::Quit);
        };
        let walked: Vec<String> = (review.parts.iter())
            .filter(|part| self.all || part.own.is_none())
            .map(|part| part.part.clone())
            .collect();
        // GitHub is asked about every account that will be shown before a
        // part is, so that a failure of the network ends the session with
        // nothing recorded.
        let shown = (review.parts.iter())
            .filter(|part| walked.contains(&part.part))
            .flat_map(|part| &part.members);
        let numbers = inka_core::policy::accounts::asked_of(shown);
        if let Err(message) = self.asked.ask_about(numbers, &mut self.answers) {
            self.failure(&message)?;
            return Ok(Flow::Quit);
        }
        let judged = review.parts.len() - walked.len();
        if judged > 0 {
            writeln!(
                self.out,
                "parts that changed: {}; {judged} you have judged, not asked about (--all asks \
                 about them)",
                review.parts.len()
            )?;
        }
        let total = walked.len();
        for (name, place) in walked.iter().zip(1..) {
            loop {
                let Some(review) = self.review()? else {
                    return Ok(Flow::Quit);
                };
                if review.formal {
                    // A record on a part of a formal version names that
                    // version, and no longer says what it replaces.
                    writeln!(
                        self.out,
                        "the version in the file is formal now: {} not asked about",
                        match total + 1 - place {
                            1 => "1 part is".to_owned(),
                            left => format!("{left} parts are"),
                        }
                    )?;
                    return Ok(Flow::On);
                }
                let Some(part) = review.parts.iter().find(|part| part.part == *name) else {
                    break;
                };
                for line in part_lines(part, (place, total), false, self.session.screen) {
                    writeln!(self.out, "{line}")?;
                }
                writeln!(self.out)?;
                match self.judgement(part)? {
                    (Flow::Quit, _) | (Flow::On, Tried::Lost) => return Ok(Flow::Quit),
                    (Flow::On, Tried::Again) => {}
                    (Flow::On, Tried::Done) => break,
                }
            }
        }
        Ok(Flow::On)
    }

    /// Asks the judgement on `part`, which is on screen, and records it.
    fn judgement(&mut self, part: &PartReview) -> io::Result<(Flow, Tried)> {
        let name = || part.part.clone();
        let has_effect = part.effects.iter().any(|effect| !effect.changed.is_empty());
        let offers: &[Offer] = if has_effect {
            &[ACCEPT, PLACE_HOLD, ABSTAIN, OPEN_EFFECT, SKIP, QUIT]
        } else {
            &[ACCEPT, PLACE_HOLD, ABSTAIN, SKIP, QUIT]
        };
        let operation = loop {
            match choose(self.session, self.out, offers)? {
                'o' => {
                    for line in effect_lines(part, true, self.session.screen) {
                        writeln!(self.out, "{line}")?;
                    }
                }
                'a' => {
                    break PartOperation::Accept {
                        part: name(),
                        comment: None,
                    };
                }
                'h' => match self.required_comment("a hold must say why")? {
                    Some(comment) => {
                        break PartOperation::Hold {
                            part: name(),
                            comment: Some(comment),
                        };
                    }
                    None => return Ok((Flow::On, Tried::Done)),
                },
                'b' => {
                    break PartOperation::Abstain {
                        part: name(),
                        comment: None,
                    };
                }
                's' => return Ok((Flow::On, Tried::Done)),
                _ => return Ok((Flow::Quit, Tried::Done)),
            }
        };
        Ok((Flow::On, self.record(operation)?))
    }

    /// Goes through the holds in force on parts that were there before the
    /// session and that the reviewer has not abstained on.
    fn holds(&mut self) -> io::Result<Flow> {
        let screen = self.session.screen;
        let Some(review) = self.review()? else {
            return Ok(Flow::Quit);
        };
        let asked: Vec<String> = (review.holds.iter())
            .filter(|hold| !self.placed.contains(&hold.id) && !review.abstained.contains(&hold.id))
            .map(|hold| hold.id.clone())
            .collect();
        let left = review.holds.len() - asked.len();
        if left > 0 {
            writeln!(
                self.out,
                "holds in force on parts: {}; {left} you placed in this session or have \
                 abstained on, not asked about",
                review.holds.len()
            )?;
        }
        for id in asked {
            loop {
                let Some(review) = self.review()? else {
                    return Ok(Flow::Quit);
                };
                // A hold that someone released meanwhile is no longer asked
                // about.
                let Some(hold) = review.holds.iter().find(|hold| hold.id == id) else {
                    break;
                };
                let header = ruled(
                    &[format!("hold on {}", screen.shown(&hold.part))],
                    self.session.screen,
                );
                writeln!(self.out, "\n{header}")?;
                for line in hold_lines(hold, self.session.screen) {
                    writeln!(self.out, "   {line}")?;
                }
                writeln!(self.out)?;
                let hold: RecordId = id.parse().expect("the identifier of a record");
                let operation =
                    match choose(self.session, self.out, &[RELEASE_HOLD, ABSTAIN, SKIP, QUIT])? {
                        'l' => match self.required_comment("a release must say why")? {
                            Some(comment) => PartOperation::Release {
                                hold,
                                comment: Some(comment),
                            },
                            None => break,
                        },
                        'b' => PartOperation::AbstainOnHold {
                            hold,
                            comment: None,
                        },
                        's' => break,
                        _ => return Ok(Flow::Quit),
                    };
                match self.record(operation)? {
                    Tried::Done => break,
                    Tried::Again => {}
                    Tried::Lost => return Ok(Flow::Quit),
                }
            }
        }
        Ok(Flow::On)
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

    /// Takes a new reading of the project. When it cannot be read, or the
    /// policy in its file is no longer the version the session started on,
    /// that is said and the session is at its end.
    fn read(&mut self) -> io::Result<()> {
        match Reading::again(self.asked.project_dir) {
            Ok(reading) if reading.version() != self.version => {
                let said = format!(
                    "the policy in the file was version {} when the session started and is \
                     version {} now: the session ends here; start `inka review --policy` again \
                     to review it as it is now",
                    self.version,
                    reading.version()
                );
                self.failure(&said)?;
                self.lost = true;
            }
            Ok(reading) => self.reading = reading,
            Err(message) => {
                self.failure(&message)?;
                self.lost = true;
            }
        }
        Ok(())
    }

    /// Records `operation` on the reading in hand and says what came of
    /// it. A record the rules take only with a reason is asked for the
    /// reason and tried again with it.
    fn record(&mut self, mut operation: PartOperation) -> io::Result<Tried> {
        let screen = self.session.screen;
        loop {
            let timestamp = (self.session.now)();
            let reviewer = self.reading.reviewer(self.asked.request, Frontend::Review);
            match apply_on_part(&reviewer, operation.clone(), self.replaced, timestamp) {
                Ok(record) => {
                    let line = recorded_line(&record, self.version, self.session.screen);
                    writeln!(self.out, "{line}")?;
                    if record.label() == Label::Hold {
                        self.placed.insert(record.id().to_string());
                    }
                    self.recorded += 1;
                    self.read()?;
                    return Ok(if self.lost { Tried::Lost } else { Tried::Done });
                }
                // A further record of this reviewer on the part must say
                // why. Nothing was written: the reason is asked for, and
                // the same operation is tried again with it.
                Err(DecideError::Refused(refusal @ Refusal::CommentRequiredAgain { .. }))
                    if comment_of(&mut operation).is_none() =>
                {
                    writeln!(self.out, "{}", screen.shown(&refusal.to_string()))?;
                    let Some(reason) = self.required_comment("a further record must say why")?
                    else {
                        return Ok(Tried::Done);
                    };
                    *comment_of(&mut operation) = Some(reason);
                }
                Err(error) => return self.not_recorded(&error),
            }
        }
    }

    /// Says what follows from an operation that was not recorded.
    fn not_recorded(&mut self, error: &DecideError) -> io::Result<Tried> {
        let screen = self.session.screen;
        let changed = has_changed(error);
        self.read()?;
        if self.lost {
            fail(&error.to_string(), self.err, self.color)?;
            return Ok(Tried::Lost);
        }
        if changed {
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
        self.failure(&error.to_string())?;
        Ok(Tried::Done)
    }

    /// Ends the session: how many decisions were recorded, and how the
    /// version in the file stands now.
    fn end(mut self) -> io::Result<Outcome> {
        writeln!(self.out, "decisions recorded: {}", self.recorded)?;
        if !self.lost
            && let Some(review) = self.review()?
        {
            if review.formal {
                writeln!(self.out, "{}", accepted_line(&review.version))?;
            }
            write_policy_not_formal(review.not_formal.as_ref(), self.session.screen, self.out)?;
        }
        Ok(if self.failed == 0 {
            Outcome::Ok
        } else {
            Outcome::Failed
        })
    }
}

/// The comment `operation` carries.
fn comment_of(operation: &mut PartOperation) -> &mut Option<String> {
    match operation {
        PartOperation::Accept { comment, .. }
        | PartOperation::Hold { comment, .. }
        | PartOperation::Abstain { comment, .. }
        | PartOperation::AbstainOnHold { comment, .. }
        | PartOperation::Release { comment, .. } => comment,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use inka_core::queue::QueueChoice;
    use inka_core::record::Timestamp;
    use serde_json::Value;

    use super::super::{Action, run};
    use super::*;

    const PLAIN: Screen = Screen {
        color: false,
        width: 60,
    };

    /// `root` rests on `leaf`, a `#power` node.
    const ARGUMENT: &str = "objective root {\n    ```\n    the root claim\n    ```\n    \
         supporters: leaf\n}\n\nfiat leaf #power {\n    ```\n    the leaf is given\n    ```\n}\n";

    /// `carol` is the chief, who accepts the parts of the policy, and
    /// `alice` the lead, who accepts the `#power` nodes.
    const FIRST: &str = "role chief { carol }\nrole lead { alice }\n\n\
         accept policy {\n    require: role(chief)\n}\n\n\
         accept * #power {\n    require: role(lead)\n}\n";

    /// A clock that never gives the same instant twice.
    fn tick() -> Timestamp {
        static SECONDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let seconds = SECONDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!(
            "2026-12-01T{:02}:{:02}:{:02}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
        .parse()
        .expect("an instant")
    }

    /// A project with `ARGUMENT` under `policy`, which no one
    /// has accepted.
    fn project(policy: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"parts\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("the manifest writes");
        fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
        fs::write(dir.path().join("argument/arg.inka"), ARGUMENT).expect("the argument writes");
        write(dir.path(), policy);
        dir
    }

    fn write(dir: &Path, policy: &str) {
        fs::write(dir.join("project.inkapolicy"), policy).expect("the policy writes");
    }

    /// The hash of the version of the policy in the file of `dir`.
    fn version(dir: &Path) -> String {
        let argument = inka_core::argument::load_argument(dir)
            .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
        let policy = argument.policy_canonical.expect("a policy");
        policy.version.to_string()
    }

    /// Runs `inka review --policy` for `approver` in the form `form`, with
    /// `--replaces` when `replaces`, answering `answers` on a terminal.
    fn reviewed(
        approver: &str,
        dir: &Path,
        replaces: Option<&str>,
        form: PolicyForm,
        answers: &str,
    ) -> (Outcome, String, String) {
        let request = Request {
            approver: approver.to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Policy {
                replaces: replaces.map(str::to_owned),
                form,
                online: false,
            },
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

    /// An interactive session of `approver` that answers `answers`, and
    /// what it printed; it does not fail.
    fn session(approver: &str, dir: &Path, answers: &str) -> String {
        let form = PolicyForm::Interactive { all: false };
        let (outcome, out, err) = reviewed(approver, dir, None, form, answers);
        assert_eq!(outcome, Outcome::Ok, "{out}{err}");
        out
    }

    /// Makes the policy in the file of `dir` formal as a first version, in
    /// a session of `founder`: its six parts are accepted.
    fn found(dir: &Path) {
        let said = session("founder", dir, "y\na\na\na\na\na\n");
        assert!(said.contains("is formal\n"), "{said}");
    }

    /// The records of `approver` in `dir`, each parsed.
    fn records_of(dir: &Path, approver: &str) -> Vec<Value> {
        fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("a record is JSON"))
            .collect()
    }

    #[test]
    fn confirming_and_accepting_every_part_of_a_first_version_makes_the_policy_formal() {
        // Arrange
        let dir = project(FIRST);
        let version = version(dir.path());

        // Act: the first version is confirmed, and each of its five parts
        // accepted.
        let said = session("founder", dir.path(), "y\na\na\na\na\na\n");

        // Assert: what is replaced is said before anything is asked.
        assert!(
            said.starts_with(
                "this change replaces no version: a first version\n[y]es  [c]hange  [q]uit > \n\
                 ── [1/5] role:chief ── added ── acceptances missing ────────\n   \
                 role:chief: no acceptance\n\n+ role chief { carol }\n\n\
                 [a]ccept  place [h]old  a[b]stain  [s]kip  [q]uit > \
                 recorded accept of role:chief, replacing no version\n"
            ),
            "{said}"
        );
        assert!(
            said.ends_with(&format!(
                "recorded accept of list, replacing no version\ndecisions recorded: 5\n\
                 the policy is accepted: version {version} is formal\n"
            )),
            "{said}"
        );
        // The records are made in the session, and name no version.
        let records = records_of(dir.path(), "founder");
        assert_eq!(records.len(), 5);
        for record in &records {
            assert_eq!(record["frontend"], "review", "{record}");
            assert_eq!(record["policy_hash"], Value::Null, "{record}");
            assert_eq!(record["label"], "accept", "{record}");
        }
        assert_eq!(records[0]["target"], "policy:role:chief");
    }

    #[test]
    fn a_changed_rule_shows_its_difference_and_opened_the_node_before_and_after() {
        // Arrange: a formal version, and an edit of one rule.
        let dir = project(FIRST);
        found(dir.path());
        let base = version(dir.path());
        write(dir.path(), &FIRST.replace("role(lead)", "any(2)"));

        // Act: carol confirms the one version in force, opens what the
        // rule changes, and accepts it.
        let said = session("carol", dir.path(), "y\no\na\n");

        // Assert
        let rule = "accept * #power";
        assert!(
            said.starts_with(&format!(
                "this change replaces version {base}\n[y]es  [c]hange  [q]uit > \n\
                 ── [1/1] rule:{rule} ── changed ── acceptances missing \n   \
                 rule:{rule}: the acceptances do not meet the rule `accept policy` of that \
                 version\n\n  {rule} {{\n-     require: role(lead, 1)\n+     require: any(2)\n  }}\n\n\
                 selects 1 node; the requirement of 1 changes\n\n\
                 [a]ccept  place [h]old  a[b]stain  [o]pen effect  [s]kip  [q]uit > \
                 selects 1 node; the requirement of 1 changes\n  \
                 leaf (fiat): the leaf is given\n    \
                 before: `{rule}`: role(lead, 1)\n    \
                 after: `{rule}`: any(2)\n\
                 [a]ccept  place [h]old  a[b]stain  [o]pen effect  [s]kip  [q]uit > \
                 recorded accept of rule:{rule}, replacing version {base}\n\
                 decisions recorded: 1\n"
            )),
            "{said}"
        );
        assert!(said.ends_with("is formal\n"), "{said}");
        let records = records_of(dir.path(), "carol");
        assert_eq!(records[0]["frontend"], "review");
        assert_eq!(records[0]["policy_hash"], Value::String(base));
    }

    /// Two formal versions that each replaced the first, on two branches,
    /// merged into `dir`, whose file then has the changes of both and one
    /// more: the hashes of the two.
    fn two_in_force(dir: &Path) -> (String, String) {
        found(dir);
        let base = version(dir);
        let replaces = Some(base.as_str());
        let accept = |part: &str| {
            let decision = Decision::Accept {
                target: part.to_owned(),
                comment: None,
                until: None,
            };
            let form = PolicyForm::Single { decision };
            let (outcome, out, err) = reviewed("carol", dir, replaces, form, "");
            assert_eq!(outcome, Outcome::Ok, "{out}{err}");
        };
        write(dir, &FIRST.replace("{ alice }", "{ alice, bob }"));
        let one = version(dir);
        accept("role:lead");
        write(
            dir,
            &FIRST
                .replace("any(1)", "any(2)")
                .replace("role(lead)", "any(2)"),
        );
        let other = version(dir);
        accept("rule:accept * #power");
        write(
            dir,
            &FIRST
                .replace("{ alice }", "{ alice, bob }")
                .replace("role(lead)", "any(2)")
                .replace("{ carol }", "{ carol, dave }"),
        );
        (one, other)
    }

    #[test]
    fn of_two_versions_in_force_the_reviewer_chooses_the_one_replaced() {
        // Arrange
        let dir = project(FIRST);
        let (one, other) = two_in_force(dir.path());

        // Act: nothing is put forward; carol takes the second of the list.
        let said = session("carol", dir.path(), "5\n2\na\nq\n");

        // Assert: the choices are listed at once, a restart among them.
        assert!(
            said.starts_with(&format!(
                "the records do not say which version this change replaces\n\
                 the version this change replaces:\n  1. version {one}\n  2. version {other}\n  \
                 3. no version: a restart\nnumber, or [q]uit > \
                 please answer a number from 1 to 3, or q\nnumber, or [q]uit > \
                 this change replaces version {other}\n\n\
                 ── [1/2] role:chief ── changed ── acceptances missing ──────\n"
            )),
            "{said}"
        );
        // Against that version, the parts it does not have so.
        assert!(said.contains("── [2/2] role:lead ── changed ──"), "{said}");
        assert!(
            said.contains(&format!(
                "recorded accept of role:chief, replacing version {other}\n"
            )),
            "{said}"
        );
        assert!(
            said.contains("decisions recorded: 1\n\nthe policy is not accepted: "),
            "{said}"
        );
        let records = records_of(dir.path(), "carol");
        let last = records.last().expect("a record");
        assert_eq!(last["policy_hash"], Value::String(other));
        assert_eq!(last["frontend"], "review");
    }

    #[test]
    fn the_forms_that_do_not_ask_fail_on_two_versions_in_force_and_list_them() {
        // Arrange
        let dir = project(FIRST);
        let (one, other) = two_in_force(dir.path());
        let before = records_of(dir.path(), "carol").len();

        // Act
        let (listed, _, list_said) = reviewed("carol", dir.path(), None, PolicyForm::List, "");
        let decision = Decision::Accept {
            target: "role:chief".to_owned(),
            comment: None,
            until: None,
        };
        let form = PolicyForm::Single { decision };
        let (single, _, single_said) = reviewed("carol", dir.path(), None, form, "");

        // Assert: nothing is chosen for the reviewer, and nothing written.
        let expected = format!(
            "error: the records do not say which version the policy in the file replaces; \
             state it with one of: --replaces {one}, --replaces {other}, --replaces none (a \
             restart)\n"
        );
        assert_eq!((listed, list_said), (Outcome::Failed, expected.clone()));
        assert_eq!((single, single_said), (Outcome::Failed, expected));
        assert_eq!(records_of(dir.path(), "carol").len(), before);
    }

    #[test]
    fn a_hold_on_a_part_is_placed_with_its_reason_and_released_in_a_later_session() {
        // Arrange
        let dir = project(FIRST);
        found(dir.path());
        let base = version(dir.path());
        write(dir.path(), &FIRST.replace("{ alice }", "{ alice, bob }"));

        // Act: erin holds the part, and is not asked about her own hold;
        // carol then releases it, and accepts the part with --all.
        let placed = session("erin", dir.path(), "y\nh\n\nwhy bob?\n");
        let form = PolicyForm::Interactive { all: true };
        let (outcome, released, err) =
            reviewed("carol", dir.path(), None, form, "y\na\nl\nagreed\n");

        // Assert
        assert!(
            placed.contains(&format!(
                "[a]ccept  place [h]old  a[b]stain  [s]kip  [q]uit > comment (required) > \
                 a hold must say why\ncomment (required) > \
                 recorded hold of role:lead, replacing version {base}\n\
                 holds in force on parts: 1; 1 you placed in this session or have abstained \
                 on, not asked about\ndecisions recorded: 1\n\n\
                 the policy is not accepted: "
            )),
            "{placed}"
        );
        assert!(placed.contains("role:lead: on hold by ? erin in inka review: why bob?\n"));
        let hold = records_of(dir.path(), "erin")[0].clone();
        assert_eq!(hold["label"], "hold");
        assert_eq!(hold["comment"], "why bob?");
        assert_eq!(hold["policy_hash"], Value::String(base.clone()));

        assert_eq!(outcome, Outcome::Ok, "{released}{err}");
        assert!(
            released.contains(&format!(
                "recorded accept of role:lead, replacing version {base}\n\n\
                 ── hold on role:lead ───────────────────────────────────────\n   \
                 role:lead: on hold by ? erin in inka review: why bob?\n"
            )),
            "{released}"
        );
        assert!(
            released.contains(
                "re[l]ease hold  a[b]stain  [s]kip  [q]uit > comment (required) > recorded release of "
            ),
            "{released}"
        );
        assert!(
            released.ends_with(&format!(
                "decisions recorded: 2\nthe policy is accepted: version {} is formal\n",
                version(dir.path())
            )),
            "{released}"
        );
        let release = records_of(dir.path(), "carol").pop().expect("a record");
        assert_eq!(release["label"], "release");
        assert_eq!(release["re"], hold_id(dir.path()));
        assert_eq!(release["frontend"], "review");
    }

    /// The identifier of the one hold recorded on a part in `dir`.
    fn hold_id(dir: &Path) -> String {
        let reading = Reading::again(dir).expect("the project reads");
        let mut holds = (reading.records.on_parts().iter())
            .filter(|record| record.label() == Label::Hold)
            .map(|record| record.id().to_string());
        holds.next().expect("a hold")
    }

    #[test]
    fn a_further_record_on_a_part_must_say_why_and_a_formal_policy_has_no_part_to_ask() {
        // Arrange: carol has abstained on the one changed part.
        let dir = project(FIRST);
        found(dir.path());
        write(dir.path(), &FIRST.replace("{ alice }", "{ alice, bob }"));
        session("carol", dir.path(), "y\nb\n");

        // Act: she is not asked again; with --all she is, and accepts.
        let nothing = session("carol", dir.path(), "y\n");
        let form = PolicyForm::Interactive { all: true };
        let (outcome, again, err) =
            reviewed("carol", dir.path(), None, form, "y\na\nread it now\n");
        let formal = session("carol", dir.path(), "");

        // Assert
        assert!(
            nothing.contains(
                "parts that changed: 1; 1 you have judged, not asked about (--all asks about \
                 them)\ndecisions recorded: 0\n"
            ),
            "{nothing}"
        );
        assert_eq!(outcome, Outcome::Ok, "{again}{err}");
        assert!(
            again.contains("   your last judgement on it: abstain\n"),
            "{again}"
        );
        assert!(
            again.contains(
                "`carol` already has a record on `policy:role:lead` as it reads now: a further \
                 record must say why, a comment is required\ncomment (required) > \
                 recorded accept of role:lead, replacing version "
            ),
            "{again}"
        );
        let accept = records_of(dir.path(), "carol").pop().expect("a record");
        assert_eq!(accept["comment"], "read it now");
        // Nothing has changed against a formal version: the session says
        // so, and asks nothing.
        assert_eq!(
            formal,
            format!(
                "the policy is accepted: version {v} is formal\nno part of the policy has \
                 changed\ndecisions recorded: 0\nthe policy is accepted: version {v} is formal\n",
                v = version(dir.path())
            )
        );
    }

    #[test]
    fn a_policy_edited_under_the_session_ends_it() {
        // Arrange: a session about to accept the second part of five.
        let dir = project(FIRST);
        let started = version(dir.path());
        let edited = FIRST.replace("{ alice }", "{ alice, bob }");
        let path = dir.path().to_owned();
        let mut calls = 0;
        // The file is edited as the clock is read for the first record:
        // after the part was shown, before the record is written.
        let mut now = move || {
            calls += 1;
            if calls == 1 {
                write(&path, &edited);
            }
            tick()
        };
        let request = Request {
            approver: "founder".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Policy {
                replaces: None,
                form: PolicyForm::Interactive { all: false },
                online: false,
            },
        };
        let mut input = Cursor::new(b"y\na\na\n".to_vec());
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

        // Assert: nothing is recorded on the edited policy, and the
        // session says why it ends.
        let (out, err) = (
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        );
        assert_eq!(outcome, Outcome::Failed, "{out}{err}");
        assert!(
            err.contains(&format!(
                "the policy in the file was version {started} when the session started and is \
                 version {} now: the session ends here",
                version(dir.path())
            )),
            "{out}{err}"
        );
        assert!(out.ends_with("decisions recorded: 0\n"), "{out}");
        assert_eq!(records_of(dir.path(), "founder"), Vec::<Value>::new());
    }

    #[test]
    fn a_pipe_is_refused_and_so_is_a_project_without_a_policy() {
        // Arrange
        let dir = project(FIRST);
        let request = |form| Request {
            approver: "carol".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::Policy {
                replaces: None,
                form,
                online: false,
            },
        };
        let piped = |dir: &Path, request: &Request| {
            let mut input = Cursor::new(Vec::new());
            let mut now = tick;
            let session = Session {
                input: &mut input,
                input_is_tty: false,
                now: &mut now,
                screen: PLAIN,
            };
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let outcome = run(dir, request, session, &mut out, &mut err, false)
                .expect("writing to vecs succeeds");
            (outcome, String::from_utf8(err).expect("UTF-8"))
        };

        // Act
        let (interactive, said) =
            piped(dir.path(), &request(PolicyForm::Interactive { all: false }));
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"parts\"\n\n[values]\nfiles = []\n",
        )
        .expect("the manifest writes");
        let (without, why) = piped(dir.path(), &request(PolicyForm::List));

        // Assert
        assert_eq!(interactive, Outcome::Failed);
        assert!(
            said.starts_with("error: standard input is not a terminal; use --policy --list"),
            "{said}"
        );
        assert_eq!(without, Outcome::Failed);
        assert_eq!(
            why,
            "error: the project has no policy: there is no part of a policy to record on\n"
        );
    }

    #[test]
    fn a_rule_with_the_filter_fresh_says_the_phase_whose_records_it_keeps() {
        // Arrange: what a rule with `fresh` asks under `current cdr`.
        let asked = [AskedOf {
            rule: "accept cell".to_owned(),
            require: Some("any(1)".to_owned()),
            only: vec!["fresh".to_owned()],
            fresh_in: Some("cdr".to_owned()),
        }];

        // Act
        let lines = asked_lines("after", &asked, PLAIN);

        // Assert
        assert_eq!(
            lines,
            ["    after: `accept cell`: any(1); only: fresh (fresh: of phase cdr)"]
        );
    }

    /// An interactive session of `carol` on `dir` through `ask`, as
    /// `--online` gives it, that answers `answers`.
    fn online(dir: &Path, ask: Ask<'_>, answers: &str) -> (Outcome, String, String) {
        let request = Request {
            approver: "carol".to_owned(),
            device: None,
            choice: QueueChoice::default(),
            verbose: false,
            action: Action::List,
        };
        let asked = Asked {
            project_dir: dir,
            request: &request,
            replaces: None,
            ask: Some(ask),
        };
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let mut now = tick;
        let mut session = Session {
            input: &mut input,
            input_is_tty: true,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let form = PolicyForm::Interactive { all: false };
        let outcome = super::run(&asked, &form, &mut session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        )
    }

    /// The lead is an account under a comment that says `erin`.
    const BY_ACCOUNT: &str = "role chief { carol }\nrole lead {\n    // erin\n    \
                              id(github:42)\n}\n\naccept policy {\n    require: role(chief)\n}\n";

    #[test]
    fn the_walk_says_who_each_account_of_a_role_is_before_it_asks() {
        // Arrange
        let dir = project(BY_ACCOUNT);
        let asked = std::cell::RefCell::new(Vec::new());
        let ask = |number: &str| {
            asked.borrow_mut().push(number.to_owned());
            Ok(Some("bob".to_owned()))
        };

        // Act: without the network, and then with it; the first role is
        // skipped and the second accepted.
        let offline = session("carol", dir.path(), "y\ns\ns\nq\n");
        let (outcome, out, err) = online(dir.path(), &ask, "y\ns\na\nq\n");

        // Assert: GitHub is asked once, though the part is read again after
        // the record, and the line stands before the prompt of its part.
        assert!(
            offline.contains(
                "id(github:42): nothing is known of this account: no record is signed by it; \
                 `--online` asks GitHub\n\n[a]ccept"
            ),
            "{offline}"
        );
        assert_eq!(outcome, Outcome::Ok, "{out}{err}");
        assert!(
            out.contains(
                "id(github:42): MISMATCH: the comment says `erin`, GitHub names `bob`\n\n[a]ccept"
            ),
            "{out}"
        );
        assert_eq!(*asked.borrow(), ["42"]);
        assert_eq!(records_of(dir.path(), "carol").len(), 1);
    }

    #[test]
    fn a_github_that_does_not_answer_ends_the_walk_before_a_part_is_shown() {
        // Arrange
        let dir = project(BY_ACCOUNT);
        let ask = |_: &str| Err("it could not be reached".to_owned());

        // Act
        let (outcome, out, err) = online(dir.path(), &ask, "y\na\na\na\na\n");

        // Assert
        assert_eq!(outcome, Outcome::Failed, "{out}{err}");
        assert_eq!(
            err,
            "error: GitHub cannot be asked who `id(github:42)` is: it could not be reached; \
             nothing is recorded\n"
        );
        assert!(!out.contains("role:chief"), "{out}");
        assert!(out.contains("decisions recorded: 0\n"), "{out}");
        assert_eq!(records_of(dir.path(), "carol"), [] as [Value; 0]);
    }

    #[test]
    fn a_styled_mismatch_reads_as_the_plain_line_once_the_style_is_stripped() {
        // Arrange: a comment that carries an escape of its own.
        let member = AccountMember::new(
            "github",
            "42",
            Some("erin\u{1b}[31m"),
            vec!["bob".to_owned()],
            Answer::NotAsked,
        );
        let colour = Screen {
            color: true,
            width: 60,
        };

        // Act
        let plain = member_line(&member, PLAIN);
        let styled = member_line(&member, colour);

        // Assert: the escape of the comment is drawn as its code point, in
        // reverse video when styled, and the style is the only escape in
        // the line.
        assert_eq!(
            plain,
            "id(github:42): MISMATCH: the comment says `erin<U+001B>[31m`, the signed records \
             name `bob`"
        );
        assert_ne!(styled, plain);
        assert!(
            styled.contains("erin\u{1b}[7m<U+001B>\u{1b}[27m[31m"),
            "{styled:?}"
        );
        assert_eq!(console::strip_ansi_codes(&styled), plain);
    }

    #[test]
    fn several_names_are_listed_as_a_sentence_lists_them() {
        let names =
            |names: &[&str]| -> Vec<String> { names.iter().map(|&name| name.to_owned()).collect() };
        assert_eq!(listed(&names(&["a"])), "`a`");
        assert_eq!(listed(&names(&["a", "b"])), "`a` and `b`");
        assert_eq!(listed(&names(&["a", "b", "c"])), "`a`, `b` and `c`");
        let renamed = AccountMember::new(
            "github",
            "1",
            Some("alice"),
            names(&["alice", "alice2"]),
            Answer::NotAsked,
        );
        assert_eq!(
            member_line(&renamed, PLAIN),
            "id(github:1): `alice` and `alice2`, from signed records"
        );
    }
}

//! What may be recorded, and when: the rules every front end records
//! through, in the one place they are applied. A record on a
//! node names the version of the policy in the file; a record
//! on a part of the policy is written by [`apply_on_part`].
//!
//! [`apply`] takes an [`Operation`] and either writes the records it stands
//! for or refuses it with a [`Refusal`] that says what is missing. Nothing
//! is written for a refused operation. The rules:
//!
//! - A comment is required on a hold, on a release, and on any record whose
//!   target already has a record from the same approver. A first accept and
//!   a first abstain need none.
//! - While a hold that has not been released stops a node, an accept or a
//!   resolved on it is not recorded. A hold the `hold` rules of the node
//!   leave out stops nothing. A hold and an abstain can always be recorded.
//! - An acceptance is an accept on a node of the pro side and a resolved on
//!   one of the con side; the label is not the reviewer's to choose.
//! - An acceptance or a dismissal may carry an `until`, the reservation of
//!   its reviewer: a phase of the project, the current one or a later one.
//!   It is refused in a project without phases, and when it names a phase
//!   the project does not list or is already past.
//! - Releases end the hold they name, and nothing else ends one. With no
//!   policy, or no `release` rule on the hold, any one release ends it;
//!   otherwise the releases must meet every `release` rule on it, and one
//!   that does not is recorded all the same and leaves the hold in force,
//!   to be released further. An abstain may name a hold instead of judging
//!   a node: the hold stays in force.
//! - A release and an abstain on a hold carry the target, the view hash and
//!   the side of the hold they refer to.
//! - Reattaching a hold that fails the overall result is a new hold on a
//!   chosen node of the same side, quoting the old one, and a release of the
//!   old one naming the new: two records, each under these rules. It is
//!   refused when a `release` rule on the old hold never counts that
//!   release: its filters leave it out, or no predicate of its requirement
//!   counts the reviewer.
//! - A node is judged from its own local view, whatever the state of the
//!   nodes it lists.
//! - No operation takes a record back. A correction is a further record.
//! - A record is new. One whose identifier the store already has is the same
//!   record, which the store keeps once where it first stood, and writing it
//!   again would be reported as done and change nothing: it is refused.
//! - An accept of the part `current` of the policy, where a rule of the
//!   version it replaces asks `eval-clean`, is recorded only while the
//!   argument passes the evaluation under that version
//!   ([`crate::clean`]).
//!
//! Which records count once they are written is [`crate::counting`]'s.

use std::collections::HashSet;
use std::path::Path;

use crate::argument::Argument;
use crate::counting::{HoldRuling, LeftOut, NotCounted, Reviewing, held_nodes};
use crate::eval::EvalError;
use crate::evidence::EvidenceSet;
use crate::graph::Side;
use crate::hash::ViewHash;
use crate::identity::Unsigned;
use crate::judge::Judge;
use crate::manifest::PhasesSection;
use crate::policy::formal::Formality;
use crate::record::node::{Label, NodeFields, Record, RecordId};
use crate::record::part::{Part, PartFields, PartRecord};
use crate::record::{Target, Timestamp};
use crate::records::{self, Records};
use crate::review::{DecideError, Reviewer, ancestors_of, current_local};
use crate::storage::{Pinned, Storage};
use crate::view::{ArgumentView, Mode, ViewNode};

/// One thing a reviewer does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    /// Agrees to the local view of the node named `target`: an accept on the
    /// pro side, a resolved on the con side. `until` is the reviewer's
    /// reservation, when they make one: the phase past which the record no
    /// longer counts.
    Accept {
        target: String,
        comment: Option<String>,
        until: Option<String>,
    },
    /// Refuses that agreement, and says why. When the text of the node
    /// stands in other places — nodes of the same kind and view hash under
    /// other nodes — a hold is written for each of them, in the same write.
    Hold {
        target: String,
        comment: Option<String>,
    },
    /// States no judgement on the node named `target`.
    Abstain {
        target: String,
        comment: Option<String>,
    },
    /// Sets aside the counterclaim named `target`, a bind of the con side
    /// whose evidence is not imported, because the evidence cannot be
    /// gathered; says why. It counts as its resolved does, on the text the
    /// bind has while its evidence is not there, and takes an `until` as an
    /// acceptance does.
    Dismiss {
        target: String,
        comment: Option<String>,
        until: Option<String>,
    },
    /// States no judgement on whether `hold` should be released.
    AbstainOnHold {
        hold: RecordId,
        comment: Option<String>,
    },
    /// Ends `hold`, and says why.
    Release {
        hold: RecordId,
        comment: Option<String>,
    },
    /// Moves a hold that fails the overall result onto the node named `to`:
    /// a new hold there, and a release of `hold`. `comment` is what the
    /// reviewer adds to the quoted comment of the old hold.
    Reattach {
        hold: RecordId,
        to: String,
        comment: Option<String>,
    },
    /// Places a hold, with the comment [`REGISTERED_FROM_SOURCE`], on every
    /// defeater of the source that is not registered ([`unregistered`]):
    /// what a review session does when it starts. All of them are written
    /// together or not at all, and nothing is written when every defeater
    /// is registered.
    Register,
    /// Places a hold on every node whose text an unreleased hold has, and
    /// that is listed by a node no unreleased hold of that text names
    /// ([`uncovered`]): what a review session does when it starts, after
    /// [`Operation::Register`]. Each hold is addressed to its node and
    /// records its ancestry, and its comment says which hold it covers and
    /// where ([`covers`]). All of them are written together or not at all,
    /// and nothing is written when every place is covered.
    Cover,
    /// Writes a defeater into the source of the argument, with the
    /// reviewer's hold on it and, for one written from a hold, the release
    /// of that hold: Raise defeater, Answer defeater and Turn into
    /// defeater. It is the one operation that writes to the argument, so
    /// it is applied by [`crate::review::apply`], which is given the
    /// project.
    ///
    /// The source and the records are one conditional step: nothing is
    /// written when the project is not what was read. The files are then
    /// replaced one after another — the source, the stored view, the
    /// records — and a failure between them puts back what was replaced:
    /// the source and the records are both there, or neither is. After a
    /// crash, or when the putting back failed too, the defeater can be in
    /// the source without its hold, and a hold it was written from
    /// unreleased ([`crate::records::record_beside`]).
    Raise(Raise),
    /// Takes over the unsigned hold `hold` as a signed one: appends a hold
    /// signed with the reviewer's device that says what `hold` says — the
    /// same `target`, `view_hash`, `side`, `comment`, `ancestors` and
    /// `tags` — and leaves `hold` as it is. Only a hold
    /// [`crate::sign_again::offered`] to the reviewer is signed again: an
    /// unsigned one that no effective release refers to, and that they have
    /// not signed again already. It writes no local view: the hold it
    /// signs again names one already, or names one that is not stored.
    SignAgain { hold: RecordId },
}

/// The comment of the hold a reviewer receives on a defeater they write
/// through the review.
pub const RAISED_IN_REVIEW: &str = "raised in review";

/// A defeater a reviewer writes without leaving the review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raise {
    /// The id of the node it argues against.
    pub on: String,
    /// The id of the new defeater.
    pub id: String,
    /// Its description.
    pub description: String,
    /// The phase of its `until:`, when it has one.
    pub until: Option<String>,
    /// The hold it is written from, which is released in the same step
    /// with a comment that names the defeater: Turn into defeater.
    pub from_hold: Option<RecordId>,
}

impl Raise {
    /// The full id of the new defeater: it is written in the namespace of
    /// the node it argues against, so `id` is qualified with that namespace.
    #[must_use]
    pub fn raised_id(&self) -> String {
        match self.on.rsplit_once("::") {
            Some((namespace, _)) => format!("{namespace}::{}", self.id),
            None => self.id.clone(),
        }
    }
}

/// Why a defeater was not written. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RaiseError {
    /// The block to write next to is in no argument file that was read.
    #[error("the source of `{on}` was not found among the argument files")]
    NoSource { on: String },
    /// The operation was handed to the rules without the project it writes
    /// to.
    #[error("a defeater is written to the project: it is applied through `review::apply`")]
    NeedsProject,
    /// The new block, or the argument with it, has findings: the first.
    #[error("the defeater is not written: {message}")]
    Invalid { message: String },
}

/// A reader over `inner` in which the file at `path` reads as `text`: the
/// project as it will be once the file is written.
struct With<'a> {
    inner: &'a dyn crate::storage::ReadText,
    path: &'a Path,
    text: &'a str,
}

impl crate::storage::ReadText for With<'_> {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        if path == self.path {
            Ok(self.text.as_bytes().to_vec())
        } else {
            self.inner.read(path)
        }
    }

    fn read_up_to(&self, path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
        if path == self.path {
            let mut content = self.text.as_bytes().to_vec();
            content.truncate(limit);
            Ok(content)
        } else {
            self.inner.read_up_to(path, limit)
        }
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<crate::storage::Entry>> {
        self.inner.list(dir)
    }
}

/// The argument file of the block `raise` argues against, by path, as it
/// reads with the defeater written into it.
fn source_with(
    project_dir: &Path,
    argument: &Argument,
    raise: &Raise,
    storage: &dyn crate::storage::ReadText,
) -> Result<(std::path::PathBuf, String), DecideError> {
    // The source with the defeater in it.
    let invalid = |message: String| DecideError::Raise(RaiseError::Invalid { message });
    // A deadline names a phase of the project: `inka check` holds the
    // source to that, and what the review writes passes the check.
    let phases = &argument.manifest.phases.order;
    if let Some(until) = &raise.until
        && !phases.contains(until)
    {
        return Err(invalid(format!(
            "`until: {until}` names no phase of the project, which has {}",
            phases.join(", ")
        )));
    }
    // The manifest takes phase names the grammar of an argument does not,
    // such as one with a space: a deadline cannot be written with those.
    if let Some(until) = &raise.until
        && !crate::format::names_a_deadline(until)
    {
        return Err(invalid(format!(
            "`until:` cannot be written with the phase name `{until}`"
        )));
    }
    let values = crate::values::load_values(project_dir, &argument.manifest.values.files, storage)
        .map_err(|error| invalid(error.to_string()))?;
    let new = crate::format::NewDefeater {
        id: &raise.id,
        description: &raise.description,
        until: raise.until.as_deref(),
    };
    // The block is found in the files of its namespace, by its id as that
    // file writes it.
    let (namespace, local) = raise
        .on
        .rsplit_once("::")
        .unwrap_or(("", raise.on.as_str()));
    let argument_dir = project_dir.join("argument");
    let mut written = None;
    for (file_id, file) in argument.source_map.files() {
        if crate::project::namespace_of(&argument_dir, &file.path) != namespace {
            continue;
        }
        match crate::format::with_defeater(file_id, &file.text, local, &new, &values) {
            Ok(Some(text)) => {
                written = Some((file.path.clone(), text));
                break;
            }
            Ok(None) => {}
            Err(errors) => {
                let first = errors
                    .first()
                    .map_or_else(String::new, |error| error.message.clone());
                return Err(invalid(first));
            }
        }
    }
    written.ok_or_else(|| {
        DecideError::Raise(RaiseError::NoSource {
            on: raise.on.clone(),
        })
    })
}

/// Checks that the hold `from` can be turned into a defeater on the node
/// `on`: that it is there, not ended, and in force on that node as the
/// argument reads now — where the hold is, not where it was addressed, so
/// that one that followed a renamed node converts. It is checked before
/// anything is edited: the release that goes with the defeater would
/// otherwise end a hold that stands on another node.
fn in_force_on_the_node(
    loaded: &Records,
    argument: &Argument,
    from: RecordId,
    on: &str,
) -> Result<(), DecideError> {
    let existing = loaded.on_nodes();
    let hold = existing
        .iter()
        .find(|record| record.label() == Label::Hold && record.id() == from)
        .ok_or(Refusal::NoSuchHold { id: from })?;
    let ruling = HoldRuling::of(argument, loaded).map_err(decide_error)?;
    if ruling.ended(hold, existing) {
        return Err(Refusal::AlreadyReleased { id: from }.into());
    }
    let in_force_on = ruling.place(hold).in_force_on;
    if !in_force_on.contains(on) {
        return Err(Refusal::NotInForceOn {
            id: from,
            on: on.to_owned(),
            in_force_on: in_force_on.into_iter().collect(),
        }
        .into());
    }
    Ok(())
}

/// Writes the defeater `raise` describes into the source of the project at
/// `project_dir`, read as `argument` through the reviewer's storage, and
/// records the reviewer's hold on it — and, for a defeater written from a
/// hold, the release of that hold — in one conditional write: when the
/// project is not what was read, neither the source nor a record is
/// written, and a write that fails part way is put back. What is left
/// after a crash, or when the putting back fails, is said where the write
/// is made ([`records::record_beside`]).
///
/// The new block is a `fiat`, written directly after the block it argues
/// against, whose `defeaters:` gains its id; nothing else in the source
/// changes ([`crate::format::with_defeater`]). The hold carries the comment
/// [`RAISED_IN_REVIEW`], and is on the defeater as the argument reads with
/// it. The release carries `turned into defeater <id>`.
///
/// With `expected`, it is written only if that is still the current hash of
/// the node it argues against. The write is conditional on everything that
/// was read through the storage, the argument files among them.
///
/// # Errors
///
/// Returns [`DecideError::Raise`] when the defeater cannot be written as
/// asked — its id is taken or is no identifier, its `until:` names no phase
/// — and otherwise as [`apply`].
pub(crate) fn raise<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    project_dir: &Path,
    argument: &Argument,
    expected: Expected,
    raise: &Raise,
    timestamp: Timestamp,
) -> Result<Vec<Record>, DecideError> {
    let view = &argument.view;
    let store = reviewer.records_dir;
    // As in `apply`: the store is read into the state, which is then held.
    records::load_to_record_with(store, reviewer.storage, reviewer.issuers)?;
    let storage = &Pinned::new(reviewer.storage);
    let loaded = records::load_to_record_with(store, storage, reviewer.issuers)?;

    if let Some(from) = raise.from_hold {
        in_force_on_the_node(&loaded, argument, from, &raise.on)?;
    }

    // The node it argues against, as it was shown.
    let attacked = view
        .node(&raise.on)
        .ok_or_else(|| DecideError::UnknownTarget {
            target: raise.on.clone(),
        })?;
    // What was shown is the hash and the side, here as for a judgement:
    // one without the other is refused.
    if expected.side.is_some() && expected.view_hash.is_none() {
        return Err(Refusal::HashMissing {
            id: attacked.id.clone(),
        }
        .into());
    }
    if expected.view_hash.is_some() && expected.side.is_none() {
        return Err(Refusal::SideMissing {
            id: attacked.id.clone(),
        }
        .into());
    }
    let current = current_local(view, attacked, &argument.evidence)?.view_hash();
    if let Some(expected) = expected.view_hash
        && expected != current
    {
        return Err(DecideError::Changed {
            id: attacked.id.clone(),
            expected,
            current,
        });
    }
    // The side of the node decides the side of what argues against it: a
    // node that changed sides is not the one the defeater was written on.
    if let Some(shown) = expected.side
        && attacked.side != Some(shown)
    {
        return Err(DecideError::SideChanged {
            id: attacked.id.clone(),
            shown,
            current: attacked.side,
        });
    }

    let invalid = |message: String| DecideError::Raise(RaiseError::Invalid { message });
    let (path, text) = source_with(project_dir, argument, raise, storage)?;

    // The argument as it reads with the defeater: what the hold is on.
    let with = With {
        inner: storage,
        path: &path,
        text: &text,
    };
    let after = crate::argument::load_argument_with(project_dir, &with).map_err(|rejected| {
        let first = rejected
            .diagnostics
            .errors
            .first()
            .map_or_else(String::new, |error| error.message.clone());
        invalid(first)
    })?;
    let state = State {
        reviewer,
        view: &after.view,
        phases: &after.manifest.phases,
        evidence: &after.evidence,
        ruling: HoldRuling::of(&after, &loaded).map_err(decide_error)?,
        existing: loaded.into_nodes(),
        timestamp,
    };
    // The new block is written in the namespace of the block it argues
    // against, so its id is qualified with that namespace.
    let raised = raise.raised_id();
    let (hold, stored) = state.judgement(
        &raised,
        Some(Label::Hold),
        Some(RAISED_IN_REVIEW.to_owned()),
        Expected::default(),
    )?;
    let mut records = vec![hold];
    if let Some(from) = raise.from_hold {
        let old = state.hold(from)?;
        records.push(state.about(
            old,
            Label::Release,
            Some(format!("turned into defeater {raised}")),
        )?);
    }
    records::record_beside(
        storage,
        store,
        &[(records[0].view_hash(), &stored)],
        &records,
        &[(path, text.into_bytes())],
    )?;
    Ok(records)
}

/// The comment of the hold a session places on a defeater that the source
/// has and the records do not.
pub const REGISTERED_FROM_SOURCE: &str = "registered from source";

/// The defeaters of the source that are not registered, by id, in the order
/// of the view of `ruling`.
///
/// A defeater is a node some node lists under `defeaters:`. A hold in
/// `records`, released or not, is *of* a defeater when it either is
/// addressed to its id or holds a text whose kind and view hash are the
/// defeater's, and it passes the `hold` rules of the defeater: the
/// registration is a hold on it, and a hold those rules leave out registers
/// nothing ([`HoldRuling::stops`]). The defeater is registered when, for each node that lists it
/// now, some hold of it records the edge from that node to the node the
/// hold is addressed to: the first step of the hold's recorded ancestry.
///
/// A rename of the defeater that leaves its text alone therefore keeps the
/// registration, an edit of its text under the same id keeps it too, and a
/// released hold stays one. A node that lists it and that no hold of it
/// names — the defeater was listed somewhere new, the lister was renamed,
/// or a defeater of the same kind and text was registered under another
/// node — leaves it unregistered. The hold must reach each lister by its
/// own record: a hold is placed on what lists a node that is taken away by
/// climbing what was recorded above the node it was addressed to, so a
/// hold addressed to a twin under another parent would let this defeater
/// be removed from its own parent without a trace.
///
/// A node no objective reaches is on neither side, takes no record, and is
/// not asked for one. A bind whose evidence is not imported is hashed with
/// its reference, and is registered as any other defeater is.
#[must_use]
pub fn unregistered(ruling: &HoldRuling<'_>, records: &[Record]) -> Vec<String> {
    let view = ruling.view();
    let evidence = ruling.evidence();
    let listed: HashSet<&str> = view
        .nodes
        .iter()
        .flat_map(|node| node.defeaters.iter().map(|entry| entry.id.as_str()))
        .collect();
    let holds: Vec<&Record> = records
        .iter()
        .filter(|record| record.label() == Label::Hold)
        .collect();
    view.nodes
        .iter()
        .filter(|node| listed.contains(node.id.as_str()) && node.side.is_some())
        .filter(|node| {
            let Ok(local) = current_local(view, node, evidence) else {
                return false;
            };
            let hash = local.view_hash();
            let of_it: Vec<&&Record> = holds
                .iter()
                .filter(|hold| {
                    (held_nodes(hold).contains(node.id.as_str())
                        || (hold.target().kind() == node.mode && hold.view_hash() == hash))
                        && ruling.stops(hold, node)
                })
                .collect();
            let names = |lister: &str| {
                of_it
                    .iter()
                    .any(|hold| names_lister(hold, lister, &node.id))
            };
            view.edges
                .iter()
                .filter(|edge| edge.child == node.id)
                .any(|edge| !names(&edge.parent))
        })
        .map(|node| node.id.clone())
        .collect()
}

/// A defeater a session does not register: the hold it would place on it
/// is left out by the `hold` rules of the defeater, and so would register
/// nothing (`policy-language.md` → Holds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unregistrable {
    /// The defeater, `<kind>:<id>`.
    pub target: String,
    /// The `hold` rules that leave the session's hold out, with the filters
    /// it does not pass.
    pub left_out: Vec<LeftOut>,
}

impl std::fmt::Display for Unregistrable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rules: Vec<String> = self
            .left_out
            .iter()
            .map(|left| format!("`{}` (only: {})", left.rule, left.filters.join(", ")))
            .collect();
        write!(
            f,
            "did not register {} from source: a hold of this session would be left out by the \
             {} {} of the policy, and would register nothing; a session whose hold {} keeps \
             registers it",
            self.target,
            if rules.len() == 1 { "rule" } else { "rules" },
            rules.join(", "),
            if rules.len() == 1 {
                "the rule"
            } else {
                "the rules"
            },
        )
    }
}

/// The defeaters a session of `reviewer` does not register when it starts
/// at `timestamp`, in the order of the view: those whose `hold` rules
/// would leave its registration hold out ([`Unregistrable`]).
///
/// # Errors
///
/// As [`apply_to`].
pub fn unregistrable<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    argument: &Argument,
    timestamp: Timestamp,
) -> Result<Vec<Unregistrable>, DecideError> {
    let loaded =
        records::load_to_record_with(reviewer.records_dir, reviewer.storage, reviewer.issuers)?;
    let ruling = HoldRuling::of(argument, &loaded).map_err(decide_error)?;
    let state = State {
        reviewer,
        view: &argument.view,
        phases: &argument.manifest.phases,
        evidence: &argument.evidence,
        // The records on nodes, in the version the project's format reads.
        existing: loaded.into_nodes(),
        ruling,
        timestamp,
    };
    Ok(state.registration_plan()?.2)
}

/// A node whose text an unreleased hold has, listed by nodes that no
/// unreleased hold of that text names: if the node were taken away, the
/// hold would not land on them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncovered {
    /// The earliest unreleased hold of the text, in record order: the one
    /// the hold that mends the gap says it covers.
    pub hold: RecordId,
    /// The node, of the kind and view hash of the hold.
    pub kind: Mode,
    pub node: String,
    /// The nodes that list it and that no unreleased hold of its text
    /// names, as `<kind>:<id>`, in the order of the view's edges.
    pub listers: Vec<String>,
    /// The kind and view hash of the holds whose place it is, when they are
    /// not the node's own: holds that stand on the node by its id, its text
    /// having changed since. `None` for holds of the node's own text.
    pub held_text: Option<(Mode, ViewHash)>,
}

/// The places an unreleased hold stands by its text and does not reach, in
/// the order of the view of `ruling`. A hold is unreleased while the
/// releases that refer to it do not end it ([`HoldRuling::ended`]).
///
/// A hold is in force on every node of its kind and view hash, and reaches
/// what lists a node that is taken away only through the ancestry a record
/// of it holds ([`place`]). When a hold is placed, a record is written for
/// each place its text stands then. A node that comes to share the text
/// later — a twin written under another node, or the same node listed
/// somewhere new — and a hold recorded before that rule, are left with a
/// lister no record names: the node could be removed, and nothing would
/// land there.
///
/// A place is a node of a side and a node that lists it. It is covered when
/// an unreleased hold of the node's kind and view hash records the edge
/// from that lister to the node the hold is addressed to, as a registration
/// is ([`unregistered`]): a rename that leaves the text alone keeps it. A
/// released hold covers nothing: it lands nowhere. A node no objective
/// reaches takes no record, and is left out.
///
/// A place is asked about only for a text one of whose unreleased holds
/// does not fail the overall result. A hold that does — its node is gone,
/// or a lister it recorded is gone with nothing recorded above it — is
/// released, reattached or abstained on before anything else in a review;
/// a further hold beside it would only stand in the way of that.
#[must_use]
pub fn uncovered(ruling: &HoldRuling<'_>, records: &[Record]) -> Vec<Uncovered> {
    let view = ruling.view();
    let evidence = ruling.evidence();
    let unreleased: Vec<&Record> = records
        .iter()
        .filter(|record| record.label() == Label::Hold && !ruling.ended(record, records))
        .collect();
    let mut found = Vec::new();
    for node in view.nodes.iter().filter(|node| node.side.is_some()) {
        let Ok(local) = current_local(view, node, evidence) else {
            continue;
        };
        let hash = local.view_hash();
        // The holds of the node's own text: a twin, or the node listed
        // somewhere new. A place is asked about unless every one of them
        // fails the overall result.
        let of_text: Vec<&Record> = unreleased
            .iter()
            .copied()
            .filter(|hold| hold.target().kind() == node.mode && hold.view_hash() == hash)
            .collect();
        let standing: Vec<&Record> = of_text
            .iter()
            .copied()
            .filter(|hold| !ruling.place(hold).fails())
            .collect();
        if !standing.is_empty() {
            found.extend(place_of(view, node, &of_text, of_text[0], None));
        }
        // The holds that stand on the node by its id, its text having
        // changed since, one text at a time in record order: only a hold of
        // that text and for the node names a place of it. Each hold is
        // judged on its own: one that fails the overall result is not asked
        // about.
        let by_id: Vec<&Record> = unreleased
            .iter()
            .copied()
            .filter(|hold| {
                !(hold.target().kind() == node.mode && hold.view_hash() == hash)
                    && held_nodes(hold).contains(node.id.as_str())
            })
            .collect();
        let mut texts: Vec<(Mode, ViewHash)> = Vec::new();
        for hold in &by_id {
            let text = (hold.target().kind(), hold.view_hash());
            if !texts.contains(&text) {
                texts.push(text);
            }
        }
        for text in texts {
            let of_it: Vec<&Record> = by_id
                .iter()
                .copied()
                .filter(|hold| (hold.target().kind(), hold.view_hash()) == text)
                .collect();
            let Some(first) = of_it
                .iter()
                .copied()
                .find(|hold| !ruling.place(hold).fails())
            else {
                continue;
            };
            found.extend(place_of(view, node, &of_it, first, Some(text)));
        }
    }
    found
}

/// The listers of `node` that none of `holds` names, as an [`Uncovered`]
/// naming `first`; `None` when every lister is named.
fn place_of(
    view: &ArgumentView,
    node: &ViewNode,
    holds: &[&Record],
    first: &Record,
    held_text: Option<(Mode, ViewHash)>,
) -> Option<Uncovered> {
    let mut listers: Vec<String> = Vec::new();
    for edge in view.edges.iter().filter(|edge| edge.child == node.id) {
        let Some(lister) = view.node(&edge.parent) else {
            continue;
        };
        let target = format!("{}:{}", lister.mode.name(), lister.id);
        let named = holds
            .iter()
            .any(|hold| names_lister(hold, &lister.id, &node.id));
        if !named && !listers.contains(&target) {
            listers.push(target);
        }
    }
    (!listers.is_empty()).then(|| Uncovered {
        hold: first.id(),
        kind: node.mode,
        node: node.id.clone(),
        listers,
        held_text,
    })
}

/// Whether `hold` names the place of `node`, a node of its text, under
/// `lister`: it records the edge from `lister` to a node it is for
/// ([`held_nodes`]), the first step of its recorded ancestry from that node,
/// or the edge from `lister` to `node` where `node` lists a node it is for.
///
/// A climb takes the first when the node is gone. The second is one step
/// further up, which a hold covering a nested twin records — a twin listed
/// by a node of its own text — and which a climb from the twin takes when
/// `node` is gone: the twin's lister is `node`, and above it `lister`. With
/// another node between them that stays, the climb ends at that node, so
/// an edge further up names nothing.
fn names_lister(hold: &Record, lister: &str, node: &str) -> bool {
    let starts = held_nodes(hold);
    let edges = hold.ancestors();
    let lists_a_start = || {
        edges
            .iter()
            .any(|[from, to]| from == node && starts.contains(to.as_str()))
    };
    edges.iter().any(|[from, to]| {
        from == lister && (starts.contains(to.as_str()) || (to == node && lists_a_start()))
    })
}

/// The comment of the hold a session places to cover `gap`: which hold it
/// covers, and on which nodes.
#[must_use]
pub fn covers(gap: &Uncovered) -> String {
    format!("covers {} on {}", gap.hold, gap.listers.join(", "))
}

/// What was on screen when an operation on a node was chosen: the
/// operation is recorded only while the node is still that.
///
/// The view hash says which text was judged. It does not cover the side of
/// the node, which follows from where the node is listed, and the side
/// decides what an acceptance is — an accept or a resolved. A node that has
/// changed sides with its text untouched is therefore not the node that was
/// judged either, and is held against the side that was shown as well.
///
/// An operation given whole on the command line was chosen on nothing that
/// was shown, and names neither. What was shown is the two together: a hash
/// without the side it was shown on is refused, and so is a side without the
/// hash, since half of what was judged would go unchecked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Expected {
    /// The hash of the local view that was shown.
    pub view_hash: Option<ViewHash>,
    /// The side the node was shown on.
    pub side: Option<Side>,
}

impl From<Option<ViewHash>> for Expected {
    fn from(view_hash: Option<ViewHash>) -> Self {
        Self {
            view_hash,
            side: None,
        }
    }
}

/// A hold in force on a node an acceptance was asked for, as a refusal names
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldInForce {
    /// Who placed it, and where.
    pub by: Judge,
    /// Why.
    pub comment: String,
    /// Where it was placed, `<kind>:<id>`.
    pub target: String,
}

/// Why an operation was not recorded. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("a {} must say why: a comment is required", .label.name())]
    CommentRequired { label: Label },
    #[error(
        "`{approver}` already has a record on `{id}` as it reads now: a further record must \
         say why, a comment is required"
    )]
    CommentRequiredAgain { id: String, approver: String },
    #[error(
        "`{id}` is on hold, and {} is not recorded on it until every hold on it is released: {}",
        article(*.label), list(.holds)
    )]
    OnHold {
        id: String,
        label: Label,
        holds: Vec<HoldInForce>,
    },
    #[error("no hold has the identifier {id}")]
    NoSuchHold { id: RecordId },
    #[error("the hold {id} is already released")]
    AlreadyReleased { id: RecordId },
    /// A hold was to be turned into a defeater on a node it is not in
    /// force on.
    #[error(
        "the hold {id} is not in force on `{on}`{}: a hold is turned into a defeater on a \
         node it is in force on",
        if .in_force_on.is_empty() {
            String::new()
        } else {
            format!(", it is in force on {}", .in_force_on.join(", "))
        }
    )]
    NotInForceOn {
        id: RecordId,
        on: String,
        in_force_on: Vec<String>,
    },
    #[error(
        "the hold {id} is in force on {}: only a hold that fails the overall result is \
         reattached; release it to end it", .in_force_on.join(", ")
    )]
    NotFailing {
        id: RecordId,
        in_force_on: Vec<String>,
    },
    /// A reattachment by a reviewer whose release the `release` rules on
    /// the old hold never count: it would add a hold and end none.
    #[error(
        "the hold {id} is not reattached by `{approver}`: reattaching releases it, and the {} \
         {} of the policy would never count that release, whoever else releases the hold",
        if .rules.len() == 1 { "rule" } else { "rules" },
        .rules.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
    )]
    ReleaseNeverCounts {
        id: RecordId,
        approver: String,
        rules: Vec<NotCounted>,
    },
    #[error(
        "`{to}` is on the {} side and the hold was placed on the {} side: a hold is \
         reattached to a node of its own side", .to_side.name(), .hold_side.name()
    )]
    OtherSide {
        to: String,
        to_side: Side,
        hold_side: Side,
    },
    #[error(
        "the {} {id} is already recorded: this is the same record, written again, and it \
         would change nothing; try again, and a record made at another time is a new one",
        .label.name()
    )]
    AlreadyRecorded { id: RecordId, label: Label },
    /// A record was to carry an `until` in a project without phases.
    #[error(
        "`until: {until}` names a phase, and the project has none: the phases are declared \
         by `phases` and `current` in the policy"
    )]
    UntilWithoutPhases { until: String },
    /// A record was to carry an `until` that names no phase of the project.
    #[error(
        "unknown phase `{until}` in `until`; the `phases` of the policy lists {}",
        crate::deadline::listing(.phases)
    )]
    UntilUnknownPhase { until: String, phases: Vec<String> },
    /// A record was to carry an `until` the project is already past.
    #[error(
        "the current phase `{current}` is past `until: {until}`: the record would count \
         for nothing"
    )]
    UntilPassed { until: String, current: String },
    /// A node was shown, by its hash, and the side it was shown on is not
    /// stated: what was shown is both.
    #[error(
        "the side `{id}` was shown on is missing: a decision on a \
         node states the side with the view hash that was shown"
    )]
    SideMissing { id: String },
    /// A side was stated for a node with no view hash: the other half of
    /// what was shown is missing, and the text that was judged is not
    /// identified.
    #[error(
        "the view hash `{id}` was shown with is missing: a decision on \
         a node states the view hash with the side that was shown"
    )]
    HashMissing { id: String },
    /// An accept or a resolved on a bind whose evidence is not imported:
    /// what it would agree to is not there yet.
    #[error("`{id}` takes no {} now: {}", .label.name(), crate::review::blocked_words(.reason))]
    WithoutEvidence {
        id: String,
        label: Label,
        reason: crate::review::BlockedReason,
    },
    /// A dismissal of a node that is not a bind of the con side whose
    /// evidence is not imported.
    #[error(
        "`{id}` cannot be dismissed: a dismissal sets aside a bind of the con side whose \
         evidence is not imported, and `{id}` {why}"
    )]
    NotDismissable { id: String, why: &'static str },
    /// A hold was to be signed again by a reviewer who has no device to
    /// sign with.
    #[error("the hold {id} is signed again with a valid certificate, and none signs here")]
    SignAgainUnsigned { id: RecordId },
    /// A hold was to be signed again that is not offered to be.
    #[error("the hold {id} is not signed again: {}", .why.words())]
    NotSignedAgain {
        id: RecordId,
        why: crate::sign_again::NotOffered,
    },
    /// An acceptance of the part `current` of the policy, where a rule of
    /// the version it replaces asks `eval-clean`, and the evaluation does
    /// not pass under that version.
    #[error(
        "the acceptance of `current` is not recorded: a rule of the version {version}, which \
         it replaces, asks for a clean evaluation (`eval-clean`), and the evaluation under \
         that version does not pass: {}",
        on_one_line(.lines)
    )]
    EvalNotClean {
        /// The version stated as replaced.
        version: ViewHash,
        /// What is not established, in the lines of `inka eval`.
        lines: Vec<String>,
    },
}

/// The lines of a report as one line, which a refusal is: each after the
/// one before it, with `; ` between them, and a line that opens a list,
/// ending with `:`, followed by its first entry directly.
fn on_one_line(lines: &[String]) -> String {
    let mut said = String::new();
    for line in lines {
        if !said.is_empty() {
            said.push_str(if said.ends_with(':') { " " } else { "; " });
        }
        said.push_str(line.trim());
    }
    said
}

fn article(label: Label) -> String {
    format!("an {}", label.name()).replace("an resolved", "a resolved")
}

fn list(holds: &[HoldInForce]) -> String {
    holds
        .iter()
        .map(|hold| format!("by {} on {} ({})", hold.by, hold.target, hold.comment))
        .collect::<Vec<_>>()
        .join("; ")
}

/// What one record says, apart from who says it, when and where.
struct Said {
    target: Target,
    view_hash: ViewHash,
    side: Side,
    label: Label,
    comment: Option<String>,
    re: Option<RecordId>,
    ancestors: Vec<[String; 2]>,
    tags: Vec<String>,
    /// The reviewer's reservation on an acceptance or a dismissal.
    until: Option<String>,
}

/// The records of the store and the current argument, as the rules read
/// them for one operation.
struct State<'a, S> {
    reviewer: &'a Reviewer<'a, S>,
    view: &'a ArgumentView,
    evidence: &'a EvidenceSet,
    /// The phases of the project, which the `until` of a record names one
    /// of.
    phases: &'a PhasesSection,
    existing: Vec<Record>,
    /// Which holds are ended, and which nodes a hold stops, under the
    /// policy of the project.
    ruling: HoldRuling<'a>,
    timestamp: Timestamp,
}

impl<S> State<'_, S> {
    /// The holds the releases that refer to them do not end: a release the
    /// `release` rules on a hold do not let end it leaves it unreleased.
    fn unreleased(&self) -> impl Iterator<Item = &Record> {
        self.existing.iter().filter(|record| {
            record.label() == Label::Hold && !self.ruling.ended(record, &self.existing)
        })
    }

    /// The hold `id` names, which must be there and not ended.
    fn hold(&self, id: RecordId) -> Result<&Record, Refusal> {
        let hold = self
            .existing
            .iter()
            .find(|record| record.label() == Label::Hold && record.id() == id)
            .ok_or(Refusal::NoSuchHold { id })?;
        if self.unreleased().any(|unreleased| unreleased.id() == id) {
            Ok(hold)
        } else {
            Err(Refusal::AlreadyReleased { id })
        }
    }

    /// `hold`, which was just made on the node it is addressed to, with a
    /// hold for each other place its text stands: each other node of the
    /// same kind and view hash that is listed by a node none of the holds
    /// before it names. Each is addressed to its own node and records that
    /// node's own ancestry; the approver, the comment and the instant are
    /// those of `hold`.
    ///
    /// A hold is in force on every node of its kind and view hash, and
    /// reaches what lists a node that is taken away only through the
    /// ancestry it recorded, which is that of the node it is addressed to.
    /// With one record, a twin under another node could be removed and
    /// nothing would land on the node that lost it. A node without such a
    /// twin gets the one record, as it is. A twin under the same node as
    /// one already named gets none: that node still lists the text while
    /// either stays. A twin no objective reaches is on no side and takes
    /// no record.
    ///
    /// Twins that appear after the hold was placed are covered when a
    /// session starts ([`Operation::Cover`]).
    fn for_each_place(
        &self,
        hold: Record,
        comment: Option<&String>,
    ) -> Result<Vec<Record>, DecideError> {
        let hash = hold.view_hash();
        let kind = hold.target().kind();
        let mut holds = vec![hold];
        for node in &self.view.nodes {
            let is_twin = node.mode == kind
                && node.side.is_some()
                && holds.iter().all(|hold| hold.target().id() != node.id)
                && current_local(self.view, node, self.evidence)
                    .is_ok_and(|local| local.view_hash() == hash);
            if !is_twin {
                continue;
            }
            let named = |lister: &str| {
                holds
                    .iter()
                    .any(|hold| names_lister(hold, lister, &node.id))
            };
            let elsewhere = self
                .view
                .edges
                .iter()
                .any(|edge| edge.child == node.id && !named(&edge.parent));
            if elsewhere {
                let (twin, _) = self.judgement(
                    &node.id,
                    Some(Label::Hold),
                    comment.cloned(),
                    Expected::default(),
                )?;
                holds.push(twin);
            }
        }
        Ok(holds)
    }

    fn node(&self, target: &str) -> Result<&ViewNode, DecideError> {
        self.view
            .node(target)
            .ok_or_else(|| DecideError::UnknownTarget {
                target: target.to_owned(),
            })
    }

    /// A record of the reviewer that says `said`, held to the rules every
    /// record is held to: it is new to the store ([`State::candidate`]), and
    /// a second record on a target must say why ([`State::says_why`]).
    fn record(&self, said: Said) -> Result<Record, DecideError> {
        let record = self.candidate(said)?;
        self.says_why(&record)?;
        Ok(record)
    }

    /// The record of the reviewer that says `said`, which must be new to
    /// the store. Whether it is comes before every other rule: the same
    /// record said again is told that it is there already — not that a
    /// comment is missing, nor that a hold placed since stands in its way —
    /// since nothing it could add would make it another record's business.
    ///
    /// The identifier of a record covers everything it says, its timestamp
    /// included, so the same thing said again at the same instant is the
    /// same record. The store keeps a record once, where it first stood, and
    /// whatever was recorded since then is still after it: a hold placed
    /// again would still be ended by the release of the first, an accept
    /// given again would still be behind the abstain that followed the
    /// first. Appending it would succeed and mean nothing, so it is refused,
    /// whatever its label.
    fn candidate(&self, said: Said) -> Result<Record, DecideError> {
        // Every record a reviewer writes is built here, so every one is signed when the reviewer has a
        // device to sign with; and checked as it will be read, so a record
        // that would not load is never written.
        // A record on a node names the version of the policy in the file,
        // and no phase in a project without phases.
        let record = built(
            self.reviewer,
            NodeFields {
                target: said.target,
                view_hash: said.view_hash,
                side: said.side,
                label: said.label,
                comment: said.comment,
                re: said.re,
                ancestors: said.ancestors,
                tags: said.tags,
                reviewer: self.reviewer.approver.to_owned(),
                timestamp: self.timestamp.clone(),
                phase: phase_of(self.reviewer),
                until: said.until,
                policy_hash: self
                    .reviewer
                    .policy_canonical
                    .map(|policy| policy.version.to_string()),
                frontend: self.reviewer.frontend,
                signature: None,
            },
        )?;
        let id = record.id();
        if self.existing.iter().any(|earlier| earlier.id() == id) {
            return Err(Refusal::AlreadyRecorded {
                id,
                label: record.label(),
            }
            .into());
        }
        Ok(record)
    }

    /// Holds `record` to the rule that a further record of its approver on
    /// its target must say why.
    ///
    /// The earlier records are held against the session, not against the
    /// record: a record drafted under a certificate alone is not verified
    /// until its key signs it, and so would be no one's own.
    fn says_why(&self, record: &Record) -> Result<(), Refusal> {
        let session = match self.reviewer.device {
            Some(device) => Reviewing::signed(device.signer()),
            None => Reviewing::unsigned(self.reviewer.approver),
        };
        let again = self.existing.iter().any(|earlier| {
            session.owns(earlier)
                && earlier.target().kind() == record.target().kind()
                && earlier.view_hash() == record.view_hash()
        });
        if again && record.comment().is_none() {
            return Err(Refusal::CommentRequiredAgain {
                id: record.target().id().to_owned(),
                approver: record.reviewer().to_owned(),
            });
        }
        Ok(())
    }

    /// A reattachment of the hold `hold` to the node `to`: the new hold,
    /// for each place the text of the destination stands, and the release
    /// of the old one, with the view to store.
    #[allow(clippy::type_complexity)]
    fn reattachment(
        &self,
        hold: RecordId,
        to: String,
        comment: Option<String>,
        expected: Expected,
    ) -> Result<(Vec<(ViewHash, crate::hash::StoredView)>, Vec<Record>), DecideError> {
        let old = self.hold(hold)?;
        let placement = self.ruling.place(old);
        if !placement.fails() {
            return Err(Refusal::NotFailing {
                id: old.id(),
                in_force_on: placement.in_force_on.into_iter().collect(),
            }
            .into());
        }
        let destination = self.node(&to)?;
        // The destination as it was shown comes first: one that has
        // changed since is answered as changed, and not as a node of
        // the other side, which it was not when it was chosen.
        self.as_shown(destination, expected)?;
        if let Some(to_side) = destination.side
            && to_side != old.side()
        {
            return Err(Refusal::OtherSide {
                to,
                to_side,
                hold_side: old.side(),
            }
            .into());
        }
        // The new hold quotes the old one: whose it was, and why.
        let quoted = format!(
            "reattached from the hold of {} on {}: {}",
            old.reviewer(),
            old.target(),
            old.comment().unwrap_or_default()
        );
        let quoted = match comment {
            Some(added) => format!("{quoted}\n{added}"),
            None => quoted,
        };
        let (new, stored) =
            self.judgement(&to, Some(Label::Hold), Some(quoted.clone()), expected)?;
        let release = self.about(
            old,
            Label::Release,
            Some(format!("reattached to {} as {}", new.target(), new.id())),
        )?;
        // Reattaching includes a release, so only someone who may release
        // the old hold reattaches it: a release the `release` rules on it
        // never count would end nothing, and leave one hold more. A draft
        // under a certificate alone is held to the rules as the record its
        // key will sign, as a registration is.
        let rules = match self.reviewer.device {
            Some(device) if !device.signs() => self
                .ruling
                .never_counting(old, &release.as_signed_by(device.signer())),
            _ => self.ruling.never_counting(old, &release),
        };
        if !rules.is_empty() {
            return Err(Refusal::ReleaseNeverCounts {
                id: old.id(),
                approver: self.reviewer.approver.to_owned(),
                rules,
            }
            .into());
        }
        // The new hold is placed as any hold is: for each place the
        // text of the destination stands. The release comes last.
        let mut written = self.for_each_place(new, Some(&quoted))?;
        let view_hash = written[0].view_hash();
        written.push(release);
        Ok((vec![(view_hash, stored)], written))
    }

    /// Holds `node` to what was shown of it, `expected`: the hash and the
    /// side, both or neither, as [`State::judgement`] does before it makes
    /// a record. For an operation that has something else to refuse about
    /// the node, so that a node that changed is answered as changed first.
    fn as_shown(&self, node: &ViewNode, expected: Expected) -> Result<(), DecideError> {
        let id = || node.id.clone();
        match (expected.view_hash, expected.side) {
            (None, None) => Ok(()),
            (None, Some(_)) => Err(Refusal::HashMissing { id: id() }.into()),
            (Some(_), None) => Err(Refusal::SideMissing { id: id() }.into()),
            (Some(_), Some(shown)) if node.side != Some(shown) => Err(DecideError::SideChanged {
                id: id(),
                shown,
                current: node.side,
            }),
            (Some(hash), Some(_)) => {
                let current = current_local(self.view, node, self.evidence)?.view_hash();
                if hash == current {
                    Ok(())
                } else {
                    Err(DecideError::Changed {
                        id: id(),
                        expected: hash,
                        current,
                    })
                }
            }
        }
    }

    /// The hold a session places on each node that an unreleased hold
    /// stands on by its text and does not reach, with the local view it is
    /// placed on. Its ancestry is the node's own, so it names every lister.
    #[allow(clippy::type_complexity)]
    fn coverings(
        &self,
        stored: &dyn Fn(ViewHash) -> Option<crate::hash::StoredView>,
    ) -> Result<(Vec<(ViewHash, crate::hash::StoredView)>, Vec<Record>), DecideError> {
        let mut views = Vec::new();
        let mut written: Vec<Record> = Vec::new();
        for gap in uncovered(&self.ruling, &self.existing) {
            if let Some(text) = gap.held_text {
                // A hold that stands on the node by its id: the hold that
                // covers it carries the text of the holds it covers, whose
                // stored view is beside their records. Without that view
                // nothing is written, and the place stays to be told of.
                let Some(view) = stored(text.1) else {
                    continue;
                };
                let record = self.by_id(&gap, text)?;
                if !views.iter().any(|(hash, _)| *hash == text.1) {
                    views.push((text.1, view));
                }
                written.push(record);
                continue;
            }
            // The hold records the ancestry of every node of its text, not
            // only the twin's: it is for each of them, and reaches each of
            // their listers, so that a release of the hold it covers leaves
            // no place for it to cover in turn.
            let hash = self
                .view
                .node(&gap.node)
                .and_then(|node| current_local(self.view, node, self.evidence).ok())
                .map(|local| local.view_hash());
            let of_text: Vec<&str> = self
                .view
                .nodes
                .iter()
                .filter(|node| node.mode == gap.kind && node.id != gap.node)
                .filter(|node| {
                    current_local(self.view, node, self.evidence)
                        .is_ok_and(|local| Some(local.view_hash()) == hash)
                })
                .map(|node| node.id.as_str())
                .collect();
            let (record, stored) = self.judgement_reaching(
                &gap.node,
                Some(Label::Hold),
                Some(covers(&gap)),
                None,
                Expected::default(),
                &of_text,
            )?;
            if !views.iter().any(|(hash, _)| *hash == record.view_hash()) {
                views.push((record.view_hash(), stored));
            }
            written.push(record);
        }
        Ok((views, written))
    }

    /// The hold that covers `gap`, a place of holds that stand on its node
    /// by its id, of `text`: addressed to the node, with that text, and
    /// with the ancestry of the node and of every node of that text, so
    /// that it is for each of them and reaches every lister at once.
    fn by_id(&self, gap: &Uncovered, text: (Mode, ViewHash)) -> Result<Record, DecideError> {
        let node = self.node(&gap.node)?;
        let side = node.side.ok_or_else(|| DecideError::NoSide {
            id: node.id.clone(),
        })?;
        let of_text: Vec<&str> = self
            .view
            .nodes
            .iter()
            .filter(|other| other.mode == text.0 && other.id != node.id)
            .filter(|other| {
                current_local(self.view, other, self.evidence)
                    .is_ok_and(|local| local.view_hash() == text.1)
            })
            .map(|other| other.id.as_str())
            .collect();
        let record = self.candidate(Said {
            target: Target::new(text.0, &node.id)?,
            view_hash: text.1,
            side,
            label: Label::Hold,
            comment: Some(covers(gap)),
            re: None,
            ancestors: ancestors_of(self.view, &[&[node.id.as_str()], &of_text[..]].concat()),
            tags: node.tags.clone(),
            until: None,
        })?;
        self.says_why(&record)?;
        Ok(record)
    }

    /// The hold a session places on each defeater that is not registered,
    /// with the local view it is placed on.
    #[allow(clippy::type_complexity)]
    fn registrations(
        &self,
    ) -> Result<(Vec<(ViewHash, crate::hash::StoredView)>, Vec<Record>), DecideError> {
        let (views, written, _) = self.registration_plan()?;
        Ok((views, written))
    }

    /// [`State::registrations`], and the defeaters left unregistered since
    /// the hold this session would place on one is left out by its `hold`
    /// rules: such a hold registers nothing, and a hold written at each
    /// start would pile up.
    #[allow(clippy::type_complexity)]
    fn registration_plan(
        &self,
    ) -> Result<
        (
            Vec<(ViewHash, crate::hash::StoredView)>,
            Vec<Record>,
            Vec<Unregistrable>,
        ),
        DecideError,
    > {
        let mut views = Vec::new();
        let mut written: Vec<Record> = Vec::new();
        let mut skipped = Vec::new();
        for id in unregistered(&self.ruling, &self.existing) {
            let (record, stored) = self.judgement(
                &id,
                Some(Label::Hold),
                Some(REGISTERED_FROM_SOURCE.to_owned()),
                Expected::default(),
            )?;
            let node = self.node(&id)?;
            // A draft under a certificate alone is held to the rules as the
            // record its key will sign: unverified, it would pass no filter
            // on who signed.
            let left_out = match self.reviewer.device {
                Some(device) if !device.signs() => self
                    .ruling
                    .left_out_by(&record.as_signed_by(device.signer()), node),
                _ => self.ruling.left_out_by(&record, node),
            };
            if !left_out.is_empty() {
                skipped.push(Unregistrable {
                    target: record.target().to_string(),
                    left_out,
                });
                continue;
            }
            // A hold for each: two defeaters of one kind and text are under
            // their own listers, and each hold records its own. The view
            // they share is stored once.
            if !views.iter().any(|(hash, _)| *hash == record.view_hash()) {
                views.push((record.view_hash(), stored));
            }
            written.push(record);
        }
        Ok((views, written, skipped))
    }

    /// Whether `node`, on `side`, takes `label` as its evidence stands: a
    /// bind whose evidence is not imported takes a hold and an abstain, and,
    /// on the con side, a dismissal; nothing that agrees to it. A dismissal
    /// is taken by such a bind only.
    fn fits_the_evidence(
        &self,
        node: &crate::view::ViewNode,
        side: Side,
        label: Label,
    ) -> Result<(), Refusal> {
        let without = crate::review::without_evidence(node, self.evidence);
        match (label, without) {
            (Label::Accept | Label::Resolved, Some(reason)) => Err(Refusal::WithoutEvidence {
                id: node.id.clone(),
                label,
                reason,
            }),
            (Label::Dismiss, without) => {
                let why = if node.mode != crate::view::Mode::Bind {
                    "is no bind"
                } else if side != Side::Con {
                    "is on the pro side"
                } else if without.is_none() {
                    "has its evidence"
                } else {
                    return Ok(());
                };
                Err(Refusal::NotDismissable {
                    id: node.id.clone(),
                    why,
                })
            }
            _ => Ok(()),
        }
    }

    /// A judgement of `label` on the node named `target`, with the local
    /// view it is made on: the record, the view's hash, and the view to
    /// store. `label` of `None` is an acceptance, whose label is the side's.
    fn judgement(
        &self,
        target: &str,
        label: Option<Label>,
        comment: Option<String>,
        expected: Expected,
    ) -> Result<(Record, crate::hash::StoredView), DecideError> {
        self.judgement_reaching(target, label, comment, None, expected, &[])
    }

    /// [`State::judgement`] of an acceptance or a dismissal, which carries
    /// the reservation `until` of its reviewer when they make one.
    fn judgement_until(
        &self,
        target: &str,
        label: Option<Label>,
        comment: Option<String>,
        until: Option<String>,
        expected: Expected,
    ) -> Result<(Record, crate::hash::StoredView), DecideError> {
        self.judgement_reaching(target, label, comment, until, expected, &[])
    }

    /// Holds the reservation `until` of a record to the phases of the
    /// project: it names one of them, the current one or a later one. A
    /// project without phases has nothing it could be compared with, and a
    /// phase the project is past would leave the record out from the start.
    fn reservable(&self, until: &str) -> Result<(), Refusal> {
        let phases = self.phases;
        let until = until.to_owned();
        if phases.is_empty() {
            return Err(Refusal::UntilWithoutPhases { until });
        }
        let index = phases.phase_index();
        let Some(&named) = index.get(until.as_str()) else {
            return Err(Refusal::UntilUnknownPhase {
                until,
                phases: phases.order.clone(),
            });
        };
        // A current phase the order does not list is an error of the
        // policy, which the evaluation reports.
        if index
            .get(phases.current.as_str())
            .is_some_and(|&current| current > named)
        {
            return Err(Refusal::UntilPassed {
                until,
                current: phases.current.clone(),
            });
        }
        Ok(())
    }

    /// [`State::judgement`], whose record also records the ancestry of each
    /// node of `also`: a hold that is for those nodes as well
    /// ([`held_nodes`]).
    fn judgement_reaching(
        &self,
        target: &str,
        label: Option<Label>,
        comment: Option<String>,
        until: Option<String>,
        expected: Expected,
        also: &[&str],
    ) -> Result<(Record, crate::hash::StoredView), DecideError> {
        let node = self.node(target)?;
        // What was shown is the hash and the side, both or neither. A side
        // alone says nothing of the text that was judged, and is not taken
        // as if the hash had been checked.
        if expected.side.is_some() && expected.view_hash.is_none() {
            return Err(Refusal::HashMissing {
                id: node.id.clone(),
            }
            .into());
        }
        // Checked where the hash is, and answered the same way: the node on
        // the other side is not the one that was shown, and the label an
        // acceptance would take there is not the one that was chosen.
        if let Some(shown) = expected.side
            && node.side != Some(shown)
        {
            return Err(DecideError::SideChanged {
                id: node.id.clone(),
                shown,
                current: node.side,
            });
        }
        let side = node.side.ok_or_else(|| DecideError::NoSide {
            id: node.id.clone(),
        })?;
        // What was shown is the hash and the side: one without the other
        // is not taken as if the side had been checked.
        if expected.view_hash.is_some() && expected.side.is_none() {
            return Err(Refusal::SideMissing {
                id: node.id.clone(),
            }
            .into());
        }
        let local = current_local(self.view, node, self.evidence)?;
        let view_hash = local.view_hash();
        if let Some(expected) = expected.view_hash
            && expected != view_hash
        {
            return Err(DecideError::Changed {
                id: node.id.clone(),
                expected,
                current: view_hash,
            });
        }
        let label = label.unwrap_or_else(|| Label::acceptance_on(side));
        if matches!(label, Label::Hold | Label::Dismiss) && comment.is_none() {
            return Err(Refusal::CommentRequired { label }.into());
        }
        self.fits_the_evidence(node, side, label)?;
        if let Some(until) = &until {
            self.reservable(until)?;
        }
        // The record first, so that one that is already in the store is
        // told so whatever has been recorded since.
        let record = self.candidate(Said {
            target: Target::new(node.mode, &node.id)?,
            view_hash,
            side,
            label,
            comment,
            re: None,
            ancestors: ancestors_of(self.view, &[&[node.id.as_str()], also].concat()),
            tags: node.tags.clone(),
            until,
        })?;
        if matches!(label, Label::Accept | Label::Resolved) {
            // A hold the `hold` rules of the node leave out stops nothing.
            let holds: Vec<HoldInForce> = self
                .unreleased()
                .filter(|hold| {
                    self.ruling.place(hold).in_force_on.contains(&node.id)
                        && self.ruling.stops(hold, node)
                })
                .map(|hold| HoldInForce {
                    by: Judge::of(hold),
                    comment: hold.comment().unwrap_or_default().to_owned(),
                    target: hold.target().to_string(),
                })
                .collect();
            if !holds.is_empty() {
                return Err(Refusal::OnHold {
                    id: node.id.clone(),
                    label,
                    holds,
                }
                .into());
            }
        }
        self.says_why(&record)?;
        Ok((record, local.stored()))
    }

    /// The hold `id` names, signed again by the reviewer: a hold that says
    /// what it says, signed with the reviewer's device. Refused when the
    /// reviewer has no device, and when the hold is not offered to them
    /// ([`crate::sign_again::not_offered`]).
    fn signed_again(&self, id: RecordId) -> Result<Record, DecideError> {
        let device = self
            .reviewer
            .device
            .ok_or(Refusal::SignAgainUnsigned { id })?;
        let hold = self
            .existing
            .iter()
            .find(|record| record.label() == Label::Hold && record.id() == id)
            .ok_or(Refusal::NoSuchHold { id })?;
        if let Some(why) =
            crate::sign_again::not_offered(&self.ruling, &self.existing, hold, device.signer())
        {
            return Err(Refusal::NotSignedAgain { id, why }.into());
        }
        self.record(Said {
            target: hold.target().clone(),
            view_hash: hold.view_hash(),
            side: hold.side(),
            label: Label::Hold,
            comment: hold.comment().map(str::to_owned),
            re: None,
            ancestors: hold.ancestors().to_vec(),
            tags: hold.tags().to_vec(),
            until: None,
        })
    }

    /// A record about `hold`, of `label`: it carries the target, the view
    /// hash and the side of the hold, and where the hold stood.
    fn about(
        &self,
        hold: &Record,
        label: Label,
        comment: Option<String>,
    ) -> Result<Record, DecideError> {
        if label == Label::Release && comment.is_none() {
            return Err(Refusal::CommentRequired { label }.into());
        }
        self.record(Said {
            target: hold.target().clone(),
            view_hash: hold.view_hash(),
            side: hold.side(),
            label,
            comment,
            re: Some(hold.id()),
            ancestors: hold.ancestors().to_vec(),
            tags: hold.tags().to_vec(),
            until: None,
        })
    }
}

/// Applies `operation` for `reviewer` to the argument of `view`: writes the
/// records it stands for, in order, and returns them — or refuses, and
/// writes nothing.
///
/// With `expected`, an operation on a node is recorded only if the node is
/// still what was shown: its current hash, and its side ([`Expected`]).
///
/// The records the rules are applied to are read through the reviewer's
/// storage, and everything the operation writes — its records and the local
/// views they name — is one write through that storage, conditional on what
/// was read ([`records::record`]): on the state of the storage as it was
/// when the rules read the store, held for this operation alone. A record
/// that lands in the store between the reading and the write therefore
/// stops the write, also when it was written through the same storage: the
/// rules were applied to a store that is no longer the one there, and
/// nothing is recorded. The two records of a reattachment are written
/// together or not at all.
///
/// No phases are read here, as no policy is: an operation whose record
/// carries an `until` is refused as in a project without phases, and
/// [`apply_to`] takes it.
///
/// # Errors
///
/// Returns [`DecideError::Refused`] with the rule that refuses the
/// operation, [`DecideError::UnknownTarget`], [`DecideError::Changed`],
/// [`DecideError::NoSide`] or [`DecideError::Unhashable`] for a node that
/// cannot be judged as asked, and [`DecideError::Store`] when the records
/// cannot be read or written, or have changed since they were read.
pub fn apply<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    view: &ArgumentView,
    evidence: &EvidenceSet,
    expected: impl Into<Expected>,
    operation: Operation,
    timestamp: Timestamp,
) -> Result<Vec<Record>, DecideError> {
    let ruled = |records: &Records| {
        HoldRuling::new(view, evidence, &PhasesSection::default(), None, records)
            .map_err(decide_error)
    };
    apply_ruled(
        reviewer,
        view,
        &PhasesSection::default(),
        ruled,
        expected.into(),
        operation,
        timestamp,
    )
}

/// [`apply`] under the policy of `argument`: its `release` rules say whether
/// a hold a release or a reattachment names is ended already, and its
/// `hold` rules which holds stop an acceptance and register a defeater
/// (`policy-language.md` → Holds). Without a policy it is [`apply`].
///
/// # Errors
///
/// As [`apply`], and [`DecideError::Policy`] when a rule of the policy
/// names a phase that is not declared.
pub fn apply_to<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    argument: &Argument,
    expected: impl Into<Expected>,
    operation: Operation,
    timestamp: Timestamp,
) -> Result<Vec<Record>, DecideError> {
    let ruled = |records: &Records| HoldRuling::of(argument, records).map_err(decide_error);
    apply_ruled(
        reviewer,
        &argument.view,
        &argument.manifest.phases,
        ruled,
        expected.into(),
        operation,
        timestamp,
    )
}

/// What reading the holds of an argument under its policy fails with, as
/// an operation is refused for it.
fn decide_error(error: EvalError) -> DecideError {
    match error {
        EvalError::LocalView(error) => DecideError::LocalView(error),
        other => DecideError::Policy(other),
    }
}

/// Applies `operation` on the argument of `view`, the holds ruled as
/// `ruled` rules them from the records of the store: the roles of the
/// reviewers are read from the versions of the policy those records make
/// formal, so the ruling is made of the records the rules are applied to.
fn apply_ruled<'a, S: Storage>(
    reviewer: &Reviewer<'_, S>,
    view: &'a ArgumentView,
    phases: &'a PhasesSection,
    ruled: impl FnOnce(&Records) -> Result<HoldRuling<'a>, DecideError>,
    expected: Expected,
    operation: Operation,
    timestamp: Timestamp,
) -> Result<Vec<Record>, DecideError> {
    let store = reviewer.records_dir;
    // The write of this operation is conditional on what this operation
    // read, and on nothing another operation has read or written since. A
    // storage keeps one state for everything that goes through it, and
    // takes in what any operation writes through it: asked for its state at
    // the time of the write, it would answer with a state that includes a
    // hold placed after the rules were applied, and the acceptance the hold
    // forbids would be recorded. So the store is read into the state, the
    // state is held as it then is, and the rules read the store through
    // that: whatever is written from here on, through this storage or any
    // other, is not in the state the write is conditional on, and stops it.
    records::load_to_record_with(store, reviewer.storage, reviewer.issuers)?;
    let storage = &Pinned::new(reviewer.storage);
    let loaded = records::load_to_record_with(store, storage, reviewer.issuers)?;
    let ruling = ruled(&loaded)?;
    let state = State {
        reviewer,
        view,
        phases,
        evidence: ruling.evidence(),
        existing: loaded.into_nodes(),
        ruling,
        timestamp,
    };

    // Everything is decided before anything is written.
    let (views, written): (Vec<_>, Vec<Record>) = match operation {
        Operation::Accept {
            target,
            comment,
            until,
        } => {
            let (record, stored) =
                state.judgement_until(&target, None, comment, until, expected)?;
            (vec![(record.view_hash(), stored)], vec![record])
        }
        Operation::Hold { target, comment } => {
            let (record, stored) =
                state.judgement(&target, Some(Label::Hold), comment.clone(), expected)?;
            // One view, which the holds for the other places of the text
            // share with this one.
            let holds = state.for_each_place(record, comment.as_ref())?;
            (vec![(holds[0].view_hash(), stored)], holds)
        }
        Operation::Dismiss {
            target,
            comment,
            until,
        } => {
            let (record, stored) =
                state.judgement_until(&target, Some(Label::Dismiss), comment, until, expected)?;
            (vec![(record.view_hash(), stored)], vec![record])
        }
        Operation::Abstain { target, comment } => {
            let (record, stored) =
                state.judgement(&target, Some(Label::Abstain), comment, expected)?;
            (vec![(record.view_hash(), stored)], vec![record])
        }
        Operation::AbstainOnHold { hold, comment } => {
            let hold = state.hold(hold)?;
            (
                Vec::new(),
                vec![state.about(hold, Label::Abstain, comment)?],
            )
        }
        Operation::Release { hold, comment } => {
            let hold = state.hold(hold)?;
            (
                Vec::new(),
                vec![state.about(hold, Label::Release, comment)?],
            )
        }
        Operation::Reattach { hold, to, comment } => {
            state.reattachment(hold, to, comment, expected)?
        }
        Operation::Raise(_) => return Err(DecideError::Raise(RaiseError::NeedsProject)),
        Operation::SignAgain { hold } => (Vec::new(), vec![state.signed_again(hold)?]),
        Operation::Register => {
            let (views, written) = state.registrations()?;
            if written.is_empty() {
                return Ok(written);
            }
            (views, written)
        }
        Operation::Cover => {
            let (views, written) = state.coverings(&|hash| {
                records::load_view_with(store, hash, reviewer.storage)
                    .ok()
                    .flatten()
            })?;
            if written.is_empty() {
                return Ok(written);
            }
            (views, written)
        }
    };

    // The views and the records in one conditional write, the views first:
    // a record never names a view that is not stored, and a reattachment is
    // not left with its new hold and without the release of the old one.
    let views: Vec<_> = views.iter().map(|(hash, view)| (*hash, view)).collect();
    records::record(storage, store, &views, &written)?;
    Ok(written)
}

/// The record `fields` make for `reviewer`: signed with the reviewer's
/// device when there is one, and verified as it will be read.
fn built<S, F: Unsigned>(reviewer: &Reviewer<'_, S>, fields: F) -> Result<F::Record, DecideError>
where
    F::Record: crate::identity::Signable,
{
    Ok(match reviewer.device {
        None => fields.build(None)?,
        Some(device) if device.signs() => {
            crate::identity::Signable::verified(device.sign(fields)?, reviewer.issuers)?
        }
        // A device that holds the certificate alone: the record carries
        // the key id and the certificate, and the key that holds them
        // signs it where it is kept, checking it then. The certificate
        // is held to the issuers the record will be read under now, as
        // the signed record is above; its signature cannot be.
        Some(device) => {
            device.issued_under(reviewer.issuers)?;
            device.sign(fields)?
        }
    })
}

/// The phase a record of `reviewer` names: the current phase, or none in
/// a project without phases.
fn phase_of<S>(reviewer: &Reviewer<'_, S>) -> Option<String> {
    (!reviewer.phase.is_empty()).then(|| reviewer.phase.to_owned())
}

/// One thing a reviewer does to a part of the policy (`policy-language.md`
/// → Reviewing the policy).
///
/// A part is named as a record names it: `role:<name>`, `phases`,
/// `current`, `list`, or `rule:<heading>` with the heading in its canonical
/// text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartOperation {
    /// Accepts the part as the policy in the file has it.
    Accept {
        part: String,
        comment: Option<String>,
    },
    /// Holds the part, and says why.
    Hold {
        part: String,
        comment: Option<String>,
    },
    /// States no judgement on the part.
    Abstain {
        part: String,
        comment: Option<String>,
    },
    /// States no judgement on whether the hold on a part `hold` names
    /// should be released: the hold stays, as with
    /// [`Operation::AbstainOnHold`] on a node.
    AbstainOnHold {
        hold: RecordId,
        comment: Option<String>,
    },
    /// Ends the hold on a part `hold` names, and says why.
    Release {
        hold: RecordId,
        comment: Option<String>,
    },
}

/// The version a record on a part of the policy replaces, which it names
/// with its `policy_hash` (`spec.md` → Records), as whoever records
/// states it (`policy-language.md` → Reviewing the policy). The core finds
/// none itself: it checks only that the version stated is formal.
///
/// Once the version of the policy in the file is formal, a record on a
/// part of it names that version itself, whatever is stated here: the
/// statement is of what a version that is not formal yet replaces, and
/// there is then nothing to state. It is not refused as a mismatch, so
/// that no caller has to find out first whether the version is formal, and
/// none can write a record on a formal version that names another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replaced {
    /// This version. Refused when it is not a formal version of the store.
    Version(ViewHash),
    /// No version: the policy in the file is a first version, or is
    /// accepted again under no policy, as a *restart* (`policy-language.md`
    /// → The first version and a restart). Never refused: whether a restart
    /// was to be made is asked by the check against the history.
    None,
}

/// Applies `operation`, on a part of the policy in the file
/// ([`Reviewer::policy_canonical`]), for `reviewer`: writes the record it stands for
/// and the canonical text of that version of the policy, under
/// `records/policies/`, in one conditional write ([`records::record_on_parts`]),
/// and returns the record — or refuses, and writes nothing, but for the
/// version of a record that is there without it: an operation that is the
/// same record again is refused as [`Refusal::AlreadyRecorded`], and stores
/// the version in the file first when it is not stored, which is how a
/// record that a failed write left without its version gets it back.
///
/// The record is signed with the reviewer's device, as a record on a node
/// is. A device that holds its certificate alone
/// ([`crate::identity::Device::certified`]) gives a draft, as it does of a
/// record on a node: the record with the `key_id` and the `cert` its
/// signature will carry and [`crate::identity::UNSIGNED_SIG`] in place of
/// the signature, written through `reviewer.storage` beside the version.
/// A draft does not verify, and a store with one does not load: whoever
/// holds such a device hands the core a storage that is not the project —
/// a page hands it the files in memory — has the key sign the draft where
/// it is kept, and writes the signed record and the version to the project
/// in one write. No draft is written to a project.
///
/// The version the record replaces, which it names as its `policy_hash`,
/// is the one `replaced` states, held to being formal; once the version in
/// the file is formal, it is that version itself ([`Replaced`]). A release
/// and an abstain of a hold name a version as any record on a part does.
///
/// The rules held here are those every record is held to: a hold and a
/// release say why, a further record of the reviewer on the same part as
/// it reads now says why, a release and an abstain of a hold name a hold
/// on a part that is not released yet, and a record is new to the store.
/// Which acceptances make a version formal is decided by
/// [`crate::policy::formal`], and not here: an acceptance that will not
/// count is recorded all the same.
///
/// One rule is of the part `current` alone. An acceptance of it that
/// names, as the version replaced, a version whose rule on `current` asks
/// `eval-clean` is recorded only while the argument of the project passes
/// the evaluation under that version ([`crate::clean`]): the evaluation of
/// the argument counts such an acceptance as it is recorded, and does not
/// evaluate again. The project is the one `reviewer.records_dir` is the
/// store of, read through the storage of `reviewer`.
///
/// # Errors
///
/// Returns [`DecideError::NoPolicy`] in a project without a
/// policy, [`DecideError::UnknownPart`] when the policy has no such part,
/// [`DecideError::AmbiguousPart`] when it has more than one of that name,
/// [`DecideError::ReplacedVersionNotFormal`] when the version stated as
/// replaced is not formal, [`DecideError::Refused`] with the rule that
/// refuses the operation, [`Refusal::EvalNotClean`] among them, and
/// [`DecideError::Store`] when the records
/// cannot be read or written, or have changed since they were read.
pub fn apply_on_part<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    operation: PartOperation,
    replaced: Replaced,
    timestamp: Timestamp,
) -> Result<PartRecord, DecideError> {
    let policy = reviewer.policy_canonical.ok_or(DecideError::NoPolicy)?;
    let store = reviewer.records_dir;
    // As in `apply`: the store is read into the state, which is then held.
    records::load_to_record_with(store, reviewer.storage, reviewer.issuers)?;
    let storage = &Pinned::new(reviewer.storage);
    let loaded = records::load_to_record_with(store, storage, reviewer.issuers)?;
    let existing = &loaded;
    let found = Formality::of_canonical(policy, existing);
    let named = if found.is_formal(policy.version) {
        Some(policy.version)
    } else {
        match replaced {
            Replaced::None => None,
            Replaced::Version(stated) if found.is_formal(stated) => Some(stated),
            Replaced::Version(stated) => {
                return Err(DecideError::ReplacedVersionNotFormal { version: stated });
            }
        }
    };
    let existing = existing.on_parts();

    let OnPart {
        part,
        view_hash,
        label,
        comment,
        re,
        released,
    } = on_part(policy, existing, operation)?;
    // A hold that is released already takes no further release or abstain.
    // That is said below, after the record is looked for in the store: the
    // same operation made again is about such a hold whenever it is a
    // release, and is answered as the record that is there.
    let already_released = re
        .filter(|_| released)
        .map(|id| Refusal::AlreadyReleased { id });
    if matches!(label, Label::Hold | Label::Release) && comment.is_none() {
        // No record is there without its reason, so none is looked for.
        return Err(already_released
            .unwrap_or(Refusal::CommentRequired { label })
            .into());
    }
    let part: Part = part
        .parse()
        .map_err(crate::record::node::RecordError::from)?;
    let record = built(
        reviewer,
        PartFields {
            part,
            view_hash,
            label,
            comment,
            re,
            reviewer: reviewer.approver.to_owned(),
            timestamp,
            phase: phase_of(reviewer),
            until: None,
            policy_hash: named.map(|version| version.to_string()),
            frontend: reviewer.frontend,
            signature: None,
        },
    )?;
    let id = record.id();
    if existing.iter().any(|earlier| earlier.id() == id) {
        // The record is there, and its version may not be: a write that
        // failed and could not be undone leaves the one without the other
        // ([`StoreError::WriteLeft`]). The same operation made again stores
        // the version, which is then all it writes, and is refused as the
        // record it is.
        records::record_on_parts(storage, store, (policy.version, &policy.text), &[])?;
        return Err(Refusal::AlreadyRecorded { id, label }.into());
    }
    if let Some(refusal) = already_released {
        return Err(refusal.into());
    }
    let session = reviewer.reviewing();
    let again = existing.iter().any(|earlier| {
        session.owns_part(earlier)
            && earlier.part() == record.part()
            && earlier.view_hash() == record.view_hash()
    });
    if again && record.comment().is_none() {
        return Err(Refusal::CommentRequiredAgain {
            id: record.target(),
            approver: record.reviewer().to_owned(),
        }
        .into());
    }
    if label == Label::Accept && record.part().to_string() == CURRENT {
        clean_under(reviewer, storage, &loaded, named)?;
    }
    records::record_on_parts(
        storage,
        store,
        (policy.version, &policy.text),
        std::slice::from_ref(&record),
    )?;
    Ok(record)
}

/// The part `current` of a policy, as a record names it.
const CURRENT: &str = "current";

/// Holds an acceptance of the part `current` that names `named` as the
/// version replaced to the `eval-clean` of that version
/// (`policy-language.md` → `eval-clean`): where a rule of it on `current`
/// asks so, the argument of the project, read through `storage` as it
/// stands, must pass the evaluation with that version in the place of the
/// policy in the file, `records` being those of the store. A version
/// whose rules do not ask it, and no version, hold the acceptance to
/// nothing. The version is read from the policy in the file when it is
/// that one, and from the store otherwise ([`crate::clean::asking`]).
///
/// The project is the one `reviewer.records_dir` is the store of. It is
/// read through the storage the record is written through, so that the
/// write is conditional on the argument that was evaluated.
fn clean_under<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    storage: &Pinned<'_, S>,
    records: &Records,
    named: Option<ViewHash>,
) -> Result<(), DecideError> {
    let Some(named) = named else {
        return Ok(());
    };
    // The version in the file is read from the file: the store may lack
    // its copy, which this write puts back. Any other version named is
    // formal, so it is stored and reads; were it not, what it asks would
    // not be known, and the record is refused as one that names a version
    // that is not formal.
    let asking = crate::clean::asking(records, reviewer.policy_canonical, named)
        .map_err(|_| DecideError::ReplacedVersionNotFormal { version: named })?;
    let Some(asking) = asking else {
        return Ok(());
    };
    let version = asking.version;
    let project_dir = reviewer.records_dir.parent().unwrap_or(Path::new(""));
    let argument =
        crate::argument::load_argument_with(project_dir, storage).map_err(|rejected| {
            Refusal::EvalNotClean {
                version,
                lines: vec![format!(
                    "the argument does not load: {}",
                    rejected
                        .diagnostics
                        .errors
                        .first()
                        .map_or_else(|| rejected.cause.to_string(), |error| error.message.clone())
                )],
            }
        })?;
    asking
        .passes(&argument, records)
        .map_err(|not_clean| Refusal::EvalNotClean {
            version,
            lines: not_clean.lines,
        })?;
    Ok(())
}

/// What a record on a part says, apart from who says it, when, and the
/// version it replaces.
struct OnPart {
    part: String,
    view_hash: ViewHash,
    label: Label,
    comment: Option<String>,
    re: Option<RecordId>,
    /// Whether the hold `re` names is released already. A record about
    /// such a hold is refused, unless it is in the store already.
    released: bool,
}

/// What `operation` says of a part of `policy`, the records on parts
/// `existing` being those of the store: the part it names, or, for a
/// release or an abstain of a hold, the part of that hold, with whether it
/// is released already.
fn on_part(
    policy: &crate::policy::canonical::Canonical,
    existing: &[PartRecord],
    operation: PartOperation,
) -> Result<OnPart, DecideError> {
    // The one part of that name. Two rules under one heading load — it is
    // `inka check` that reports them — and have one name and two hashes: a
    // record on that name would be on whichever comes first.
    let part_of = |name: &str| {
        let mut named = policy.parts.iter().filter(|part| part.name == name);
        match (named.next(), named.next()) {
            (Some(part), None) => Ok(part),
            (Some(_), Some(_)) => Err(DecideError::AmbiguousPart {
                part: name.to_owned(),
            }),
            (None, _) => Err(DecideError::UnknownPart {
                part: name.to_owned(),
            }),
        }
    };
    // A record about a hold, a release or an abstain: the hold is there,
    // and the record carries its target and its view hash, as one about a
    // hold on a node does. Whether the hold is released is left to the
    // caller, which refuses a new record about one that is.
    let about = |hold: RecordId, label: Label, comment: Option<String>| {
        let held = existing
            .iter()
            .find(|record| record.label() == Label::Hold && record.id() == hold)
            .ok_or(Refusal::NoSuchHold { id: hold })?;
        let released = existing
            .iter()
            .any(|record| record.label() == Label::Release && record.re() == Some(hold));
        Ok::<_, DecideError>((
            held.part().to_string(),
            held.view_hash(),
            label,
            comment,
            Some(hold),
            released,
        ))
    };
    let (part, view_hash, label, comment, re, released) = match operation {
        PartOperation::Accept { part, comment } => {
            let found = part_of(&part)?;
            (
                found.name.clone(),
                found.hash,
                Label::Accept,
                comment,
                None,
                false,
            )
        }
        PartOperation::Hold { part, comment } => {
            let found = part_of(&part)?;
            (
                found.name.clone(),
                found.hash,
                Label::Hold,
                comment,
                None,
                false,
            )
        }
        PartOperation::Abstain { part, comment } => {
            let found = part_of(&part)?;
            (
                found.name.clone(),
                found.hash,
                Label::Abstain,
                comment,
                None,
                false,
            )
        }
        PartOperation::AbstainOnHold { hold, comment } => about(hold, Label::Abstain, comment)?,
        PartOperation::Release { hold, comment } => about(hold, Label::Release, comment)?,
    };
    Ok(OnPart {
        part,
        view_hash,
        label,
        comment,
        re,
        released,
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::With;
    use crate::storage::{Entry, ReadText};

    /// A reader that holds one file and answers bounded reads only: a read
    /// of the whole file is a failure, so a bounded read that falls back to
    /// one is caught. It notes the limit it was asked with.
    struct BoundedOnly {
        path: PathBuf,
        content: &'static [u8],
        asked: std::cell::Cell<Option<usize>>,
    }

    impl ReadText for BoundedOnly {
        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            Err(std::io::Error::other(format!(
                "{} was read whole",
                path.display()
            )))
        }

        fn read_up_to(&self, path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
            assert_eq!(path, self.path);
            self.asked.set(Some(limit));
            Ok(self.content[..self.content.len().min(limit)].to_vec())
        }

        fn list(&self, _dir: &Path) -> std::io::Result<Vec<Entry>> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn a_bounded_read_through_the_reader_of_a_written_file_is_bounded_for_every_path() {
        // Arrange: the file that is written reads as its new text, and the
        // other file is the inner reader's.
        let inner = BoundedOnly {
            path: PathBuf::from("project/figures/f.png"),
            content: b"0123456789",
            asked: std::cell::Cell::new(None),
        };
        let written = Path::new("project/argument/a.inka");
        let reader = With {
            inner: &inner,
            path: written,
            text: "the new text",
        };

        // Act
        let replaced_whole = reader.read_up_to(written, 100);
        let replaced_cut = reader.read_up_to(written, 7);
        let asked_of_the_inner_for_the_written = inner.asked.get();
        let other_cut = reader.read_up_to(&inner.path, 4);
        let other_whole = reader.read_up_to(&inner.path, 100);

        // Assert: the replacement for the path that is written, cut at the
        // limit, with the inner reader not asked; for another path, the
        // inner reader's bounded read with the limit given.
        assert_eq!(replaced_whole.expect("it reads"), b"the new text");
        assert_eq!(replaced_cut.expect("it reads"), b"the new");
        assert_eq!(asked_of_the_inner_for_the_written, None);
        assert_eq!(other_cut.expect("it reads"), b"0123");
        assert_eq!(other_whole.expect("it reads"), b"0123456789");
        assert_eq!(inner.asked.get(), Some(100));
        // An unbounded read of another path is still the inner reader's.
        assert!(reader.read(&inner.path).is_err());
    }
}

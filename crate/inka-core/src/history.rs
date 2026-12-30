//! The check of the records of a project against the history.
//!
//! A record line, once it is in a commit, is never changed or removed, and
//! neither is a stored view. Nothing in the file can show that its last line
//! was deleted; the history can. So what the commits hold under the records
//! directory is held against what follows them: each parent commit of `HEAD`
//! against `HEAD`, and `HEAD` against the working tree.
//!
//! - every line of a record file of the earlier one must be present, in the
//!   same order, in the file of the later one. Lines added between them are
//!   allowed — two branches that appended to one file merge that way — so
//!   the earlier lines are a subsequence of the file's, not a prefix of it.
//!   A file that is gone has none of its lines;
//! - every stored view of the earlier one must be there with the same bytes,
//!   and so must every stored version of the policy.
//!
//! A line is compared as bytes, without the line feed that ends it and
//! nothing else: a carriage return is part of the line. What no commit holds
//! is not looked at, and neither is the index.
//!
//! That is one step, the last. [`check_since`] makes the comparison of a
//! commit with its parents for every commit of a range, so that a line
//! removed several commits ago is seen: what a shared branch runs on the
//! commits of a pull request.
//!
//! The same steps are held to the versions of the
//! policy (`docs/en/design/policy-language.md` → Reviewing the policy, the
//! check against the history). From one commit alone, a record that names
//! an old version because it is old cannot be told from one written today
//! under that name by someone who has left a role; a step can tell, since
//! it has the line in the commit and not in a parent of it.
//!
//! A commit gives two facts by itself ([`Standing`]), read from its policy
//! file, its stored versions and its records on parts as the evaluation
//! reads them from the working tree: which versions are formal in it, the
//! holds in force counted, and which versions a version rests on — those
//! it replaced, directly or through other versions. A version has been
//! *replaced* in a commit when a formal version of that commit, other than
//! itself, rests on it, and it is not the version in the file of that
//! commit, formal there ([`Standing::replaced`]). No commit says which
//! version is the latest, and no rule asks for one. For each commit against
//! its parents — never for the working tree, whose lines no commit holds
//! yet:
//!
//! - a record line on a node the commit adds must not name a version that
//!   has been replaced both in the commit and in the parent;
//! - a record line on a part of the policy the commit adds must not name a
//!   version that has been replaced in the parent;
//! - a hold on a part of the policy the commit adds must name a formal
//!   version, where a version that is formal in the commit or in a parent
//!   has a part of that name: one that names none keeps every version that
//!   has the part from being formal, the one in force among them, so that
//!   the version it replaced would count as not replaced;
//! - an acceptance of the part `current` the commit adds, under a version
//!   whose rule on `current` asks `eval-clean`, must be one the commit
//!   passes the evaluation with: the evaluation of the argument counts
//!   such an acceptance as it is recorded, so the step that adds it is
//!   where it is verified ([`clean_held`]). For that step, and for no
//!   other, the argument, the values and the evidence of the commit are
//!   read as well ([`ReadText::tree_at`]);
//! - the version in the file of the commit, once it is formal, must be
//!   formal in the parent or rest on a version that is, where the parent
//!   has a formal version. One that does neither is a restart, and fails
//!   the one step that makes it: the step in which it is formal, the holds
//!   in force counted, so that one a hold keeps from being formal fails the
//!   step that releases the hold;
//! - the version in the file of the commit, once it is formal, must not
//!   have been replaced in the parent: a replaced version put back;
//! - the version in the file of the commit, once it is formal, must be the
//!   version in force in the first parent of the commit, or rest on it as
//!   the commit says ([`Standing::rests_on`]): a change of the policy is
//!   accepted under the version in force, and a formal version beside it,
//!   which replaced another version, is not put in its place. The version
//!   in force in a commit is the version in its file, formal there; where
//!   the version in the file is not formal, or there is no file, the formal
//!   versions that have not been replaced in it, one of which is enough
//!   ([`Standing::in_force`]). Said of a step that is neither a restart nor
//!   a version put back, which are said as those;
//! - a commit must not take the policy away where the parent has a policy
//!   and a formal version.
//!
//! After a restart, the versions that were formal before it count as
//! replaced as well, in a commit whose version in the file is formal: they
//! are the ones that have nothing in common with it
//! ([`Standing::left_behind`]).
//!
//! Of a merge, a line is added when no parent has it, and one parent in
//! which a version has been replaced is enough to fail. The first parent
//! alone says which version is in force: a merge keeps the policy of the
//! branch it is made on, or has a version that rests on it, whatever the
//! policy of the branch that is merged. A restart is still read against
//! every parent: a version that rests on a formal version of one parent
//! at least is none.
//!
//! The check holds a step to its parents and to nothing earlier, by the
//! structure of the commits and never by a time. A record that names a
//! version that has not been replaced passes, whichever it is: a formal
//! version beside the one in the file, or a hash the commit does not know.
//!
//! For each state of a step, the commit or a parent of it, the check has
//! everything it reads of that state, or the step is said not to be
//! checked ([`What::is_not_checked`]): "no policy" is never put in the
//! place of "the policy could not be read". A state without a manifest, or
//! whose manifest names no policy, has no policy, and that is a fact it
//! gives whole. A state whose manifest does not read, whose
//! manifest names a policy file the state cannot supply as a policy that
//! reads, or whose records or stored versions do not read is not read, and
//! the working tree is not read in its place. One function says which
//! ([`held_of`]).
//!
//! Where a parent of a step is not read, the step is still held to what
//! the parents that were read establish by themselves, and to nothing a
//! parent that is not read could rule out. Each thing a step can break
//! names the parents it rests on ([`What::rests_on`]) — one parent, the
//! first, or every one — and is reported only when those were read: one
//! function says so for all of them ([`established`]).
//!
//! The history is read through the storage interface
//! ([`ReadText::committed`], [`ReadText::committed_since`]); this module only
//! compares. Each reading names `HEAD` anew: readings that name other
//! commits are not put together ([`Unread::Moved`]).
//!
//! [`check`] reads three times, each reading apart. The first is of the
//! records directory and of nothing else, and the record lines and the
//! stored views are compared on it before anything more is asked
//! ([`check_records`]): which paths are compared is told from the paths
//! alone ([`Covered::Records`]). Everything the versions of the policy need
//! beyond it comes after: the manifests, then the policy files they name.
//! A failure of either takes nothing from the comparison that was made:
//! the versions of the policy alone are said not to be checked
//! ([`What::PoliciesUnread`]), the stored versions among them, since
//! whether a commit keeps any is what its manifest says.
//!
//! [`check_since`] reads the manifests of its range, and then its files in
//! one reading. A reading that fails there is an error, and nothing is
//! reported as a check: a range that cannot be read is never a check that
//! is passed over.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use crate::argument::{Argument, load_argument_with};
use crate::identity::Issuers;
use crate::manifest::parse_manifest;
use crate::policy::canonical;
use crate::policy::formal::Standing;
use crate::record::Recorded;
use crate::record::node::{Label, RecordId, same_name};
use crate::record::part::PartRecord;
use crate::records::{
    self, POLICIES_DIR, POLICY_EXTENSION, RECORDS_DIR, Records, VIEWS_DIR, version_file,
    without_carriage_returns,
};
use crate::storage::{Committed, Ends, InMemory, Parent, RangeError, ReadText, Step, Tree, Unread};

/// The manifest of a project, by its path inside the project.
const MANIFEST: &str = "inka.toml";

/// One thing a commit holds that is not as it was in what follows it; or
/// one thing `HEAD` adds or changes that the versions of the
/// policy do not allow ([`What::ReplacedOnNode`], [`What::ReplacedOnPart`],
/// [`What::HoldNamesNoFormalVersion`], [`What::Restart`], [`What::PutBack`],
/// [`What::NotContinued`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// The file, by the path the core forms for it.
    pub path: PathBuf,
    /// What of the file it is.
    pub what: What,
    /// The commit that holds it.
    pub held_by: Holder,
    /// Whether the working tree lacks it too, when a parent commit holds it
    /// and `HEAD` lacks it. What `HEAD` holds is missing from the working
    /// tree, which is the only place it can be missing from.
    pub from_working_tree: FromWorkingTree,
}

/// Whether the working tree lacks what `HEAD` lacks of a parent commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FromWorkingTree {
    /// It is in the working tree: put back there, and not committed yet.
    No,
    /// It is missing from the working tree as well.
    Yes,
    /// The line stands several times in the parent's file, and the working
    /// tree lacks at least one of those copies: which one is not something
    /// the files can tell, so it is not said of this line in particular.
    ACopy,
}

/// The commit that holds what is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// A parent commit of `HEAD`, by its short id: `HEAD` lacks what it
    /// holds.
    Parent(String),
    /// `HEAD`: the working tree lacks what it holds.
    Head,
}

/// What a commit holds that is not as it was.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum What {
    /// A line of a record file, by its number in the commit's file, from 1.
    Line(usize),
    /// A stored view: the file is gone, or its bytes differ.
    View,
    /// A stored version of the policy: the file is gone, or its bytes
    /// differ.
    Version,
    /// The whole file, which the working tree has with CRLF line endings
    /// where `HEAD` has LF: what `HEAD` has is all there once the carriage
    /// returns are dropped. Said once for the file, in place of every line.
    LineEndings,
    /// The path, which the commit holds as a symbolic link where a record
    /// file or a stored view goes: the commit has where the link leads, and
    /// not the records, so there is nothing to compare.
    Link,
    /// The same for the directory of the records, of the stored views or
    /// of the stored versions of the policy.
    LinkedDirectory,
    /// A line of a record file the commit adds, by its number in the
    /// commit's file, from 1: a record on a node that names a version of
    /// the policy that has been replaced in the commit and in a parent of
    /// it.
    ReplacedOnNode(usize),
    /// The same for a record on a part of the policy, which names a version
    /// that has been replaced in a parent of the commit.
    ReplacedOnPart(usize),
    /// A line of a record file the commit adds, by its number in the
    /// commit's file, from 1: a hold on a part of the policy that names no
    /// version, or one that is not formal, while a formal version has a
    /// part of that name. Such a hold keeps every version that has the part
    /// from being formal, the one in force among them. But for the review
    /// of a restart, it is written by hand: the recording names the
    /// version. A line that writes again a record a parent of the commit
    /// has is not a hold the commit adds.
    HoldNamesNoFormalVersion {
        /// The number of the line.
        line: usize,
        /// The part the hold is on, as its record names it.
        part: String,
    },
    /// A line of a record file the commit adds, by its number in the
    /// commit's file, from 1: an acceptance of the part `current` of the
    /// policy that names a version whose rule on `current` asks
    /// `eval-clean`, while the argument of the commit does not pass the
    /// evaluation under that version. The recording writes no such
    /// acceptance: this one was written past it.
    NotClean {
        /// The number of the line.
        line: usize,
        /// What the evaluation says, in a few words: how many nodes are
        /// established, with the holds that fail the overall result and
        /// that the version is not formal when either is so, or why it
        /// could not run.
        summary: String,
    },
    /// The same line, where what the evaluation reads of the commit beyond
    /// its records and its policy — its argument, its values and its
    /// evidence — cannot be read from the commit: the acceptance was not
    /// held to `eval-clean`.
    CleanNotChecked {
        /// The number of the line.
        line: usize,
        /// Why the commit is not evaluated.
        why: String,
    },
    /// The policy file of the commit, whose version is formal, and neither
    /// is formal in a parent of the commit nor rests on a version that is:
    /// a restart of the policy.
    Restart,
    /// The policy file of the commit, whose version is formal and has been
    /// replaced in a parent of the commit: a replaced version put back.
    PutBack,
    /// The policy file of the commit, whose version is formal and is
    /// neither the version in force in the first parent of the commit nor
    /// one that rests on it: the policy does not continue from the one of
    /// the first parent. Said of a step that is neither a restart nor a
    /// version put back.
    NotContinued,
    /// The manifest of the commit, which names no policy or is not there, where a parent of the commit had a policy with a
    /// formal version: the policy is taken away.
    PolicyRemoved,
    /// The directory of the records of the commit, whose record lines do
    /// not read, or which holds a symbolic link where the check looks: the
    /// versions they name were not checked. Said of `HEAD` as of any other
    /// commit: the evaluation that follows reads the working tree, which
    /// may hold other lines, and may name the line as well. A symbolic link is also named by itself ([`What::Link`]).
    Unreadable,
    /// The manifest of the commit, which names a policy file the commit
    /// cannot supply: one outside the project, or one the commit does not
    /// hold as a file that reads as a policy. The versions of the policy
    /// were not checked for the step, and nothing else is read in its
    /// place.
    PolicyUnread,
    /// The same for the manifest of a parent of the commit.
    ParentPolicyUnread,
    /// The manifest of the commit, which the commit holds and which does
    /// not read: whether the commit has a policy is not known, and the
    /// versions of the policy were not checked for the step.
    ManifestUnread,
    /// The same for the manifest of a parent of the commit.
    ParentManifestUnread,
    /// The directory of the records of a parent of the commit, whose
    /// record lines do not read, or which holds a symbolic link where the
    /// check looks: how the versions stand in the parent is not known, and
    /// the versions of the policy were not checked for the step.
    ParentUnreadable,
    /// The directory of the stored versions of the policy of the commit,
    /// one of which does not read: it is not UTF-8, or does not hash to
    /// its name. Which version is formal in the commit is not known, and
    /// the versions of the policy were not checked for the step. Said of
    /// `HEAD` as of any other commit: the evaluation that follows reads
    /// the working tree, which may hold other files.
    VersionsUnreadable,
    /// The same for the stored versions of a parent of the commit.
    ParentVersionsUnreadable,
    /// The manifest of `HEAD`: the manifests of `HEAD` and of its parents,
    /// or the policy files they name, were asked of the history, and that
    /// reading failed, for the reason given. The versions of the policy
    /// were not checked, the stored versions among them; the record lines
    /// and the stored views, which were read before and apart, were
    /// compared all the same. Said by the check of one step only
    /// ([`check`]): a range that cannot be read is an error.
    PoliciesUnread(Unread),
}

/// Which parents of a step a finding of the check of the versions rests
/// on ([`What::rests_on`]): which of them must have been read for the
/// finding to be reported. A parent that is not read ([`Held::NotRead`])
/// is one of which nothing is known, never one without a policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestsOn {
    /// One parent: the finding says that some parent has something — a
    /// version that has been replaced in it, a policy with a formal
    /// version, a formal version with a part of some name. The parent that
    /// has it was read, and whatever another parent holds does not undo
    /// it. A finding the commit establishes by itself is of this kind too:
    /// no parent is needed for it.
    OneParent,
    /// The first parent, which alone says which version is in force.
    TheFirstParent,
    /// Every parent: the finding says that no parent has something — a
    /// formal version the policy is, or rests on. A parent that is not
    /// read may have it.
    EveryParent,
}

impl What {
    /// Which parents of the step a finding rests on, for each thing the
    /// check of the versions holds a commit to against its parents; `None`
    /// for everything else: what is missing or changed, a symbolic link,
    /// and what says that a step was not checked.
    ///
    /// Every [`What`] is named here, so that one that is added is placed.
    #[must_use]
    pub const fn rests_on(&self) -> Option<RestsOn> {
        match self {
            What::ReplacedOnNode(_)
            | What::ReplacedOnPart(_)
            | What::HoldNamesNoFormalVersion { .. }
            | What::NotClean { .. }
            | What::PutBack
            | What::PolicyRemoved => Some(RestsOn::OneParent),
            What::NotContinued => Some(RestsOn::TheFirstParent),
            What::Restart => Some(RestsOn::EveryParent),
            What::Line(_)
            | What::View
            | What::Version
            | What::LineEndings
            | What::Link
            | What::LinkedDirectory
            | What::Unreadable
            | What::PolicyUnread
            | What::ParentPolicyUnread
            | What::ManifestUnread
            | What::ParentManifestUnread
            | What::ParentUnreadable
            | What::VersionsUnreadable
            | What::ParentVersionsUnreadable
            | What::CleanNotChecked { .. }
            | What::PoliciesUnread(_) => None,
        }
    }

    /// Whether this says that a step was not held to the versions of the
    /// policy, since something the check reads of the commit or of a
    /// parent of it cannot be read: nothing is known to be wrong, and the
    /// check asked for was not made for the step.
    #[must_use]
    pub const fn is_not_checked(&self) -> bool {
        matches!(
            self,
            What::Unreadable
                | What::ParentUnreadable
                | What::PolicyUnread
                | What::ParentPolicyUnread
                | What::ManifestUnread
                | What::ParentManifestUnread
                | What::VersionsUnreadable
                | What::ParentVersionsUnreadable
                | What::CleanNotChecked { .. }
                | What::PoliciesUnread(_)
        )
    }

    /// What is said of a commit that is not held to the versions of the
    /// policy, `commit` being how it is named, `parents` how its parents
    /// are and `first` how the first of them is; `None` for what is said of
    /// a file that is missing or changed.
    ///
    /// The path, the line number in the commit, and the commit: never the
    /// text of the line.
    fn of_versions(&self, path: &Path, commit: &str, parents: &str, first: &str) -> Option<String> {
        let path = path.display();
        Some(match self {
            What::ReplacedOnNode(line) => format!(
                "{path}: line {line}, which {commit} adds, names a version of the policy that \
                 has been replaced in {commit} and in {parents}: a record names the version it \
                 is written under"
            ),
            What::ReplacedOnPart(line) => format!(
                "{path}: line {line}, which {commit} adds, is on a part of the policy and names \
                 a version that has been replaced in {parents}"
            ),
            What::HoldNamesNoFormalVersion { line, part } => format!(
                "{path}: line {line}, which {commit} adds, is a hold on the part `{part}` of \
                 the policy and names no formal version, while a formal version has that part: \
                 a hold on a part names the version it is placed under, and one that names \
                 none keeps every version that has the part from being formal"
            ),
            What::NotClean { line, summary } => format!(
                "{path}: line {line}, which {commit} adds, is an acceptance of the part \
                 `current` of the policy under a version whose rule asks for a clean evaluation \
                 (`eval-clean`), and the argument of {commit} does not pass the evaluation under \
                 that version ({summary}): such an acceptance is recorded only while the \
                 evaluation passes"
            ),
            What::CleanNotChecked { line, why } => format!(
                "{path}: line {line}, which {commit} adds, is an acceptance of the part \
                 `current` of the policy under a version whose rule asks for a clean evaluation \
                 (`eval-clean`), and {commit} cannot be evaluated ({why}), so the acceptance was \
                 not checked against the history"
            ),
            What::Restart => format!(
                "{path}: the policy of {commit} is formal and rests on no version that is formal \
                 in {parents}: it is a restart of the policy, which fails the check of the step \
                 that makes it"
            ),
            What::PutBack => format!(
                "{path}: the policy of {commit} is a version that has been replaced in \
                 {parents}: it is put back, which fails the check of the step that does it"
            ),
            What::NotContinued => format!(
                "{path}: the version of the policy in {commit} is not the one in force in \
                 {first}, nor based on it: the change must be accepted under the version in \
                 force"
            ),
            What::PolicyRemoved => format!(
                "{path}: {commit} has no policy, and a version of the policy was formal in \
                 {parents}: the policy is removed, which fails the check of the step that does it"
            ),
            What::Unreadable => format!(
                "{path}: the records of {commit} cannot be read, so the versions of the policy \
                 they name were not checked against the history"
            ),
            What::PolicyUnread => format!(
                "{path}: the policy file the manifest of {commit} names cannot be read from that \
                 commit, so the versions of the policy were not checked against the history"
            ),
            What::ParentPolicyUnread => format!(
                "{path}: the policy file the manifest of {parents} names cannot be read from \
                 that commit, so the versions of the policy of {commit} were not checked against \
                 the history"
            ),
            What::ManifestUnread => format!(
                "{path}: the manifest of {commit} cannot be read from that commit, so the \
                 versions of the policy were not checked against the history"
            ),
            What::ParentManifestUnread => format!(
                "{path}: the manifest of {parents} cannot be read from that commit, so the \
                 versions of the policy of {commit} were not checked against the history"
            ),
            What::ParentUnreadable => format!(
                "{path}: the records of {parents} cannot be read, so the versions of the policy \
                 of {commit} were not checked against the history"
            ),
            What::VersionsUnreadable => format!(
                "{path}: the stored versions of the policy of {commit} cannot be read, so the \
                 versions of the policy were not checked against the history"
            ),
            What::ParentVersionsUnreadable => format!(
                "{path}: the stored versions of the policy of {parents} cannot be read, so the \
                 versions of the policy of {commit} were not checked against the history"
            ),
            What::PoliciesUnread(reason) => format!(
                "{path}: the manifests of {commit} and of its parents, or the policy files they \
                 name, could not be read from the history ({reason}), so the versions of the \
                 policy of {commit} were not checked against the history"
            ),
            _ => return None,
        })
    }
}

impl fmt::Display for Missing {
    /// The path, the line number in the commit, and the commit: never the
    /// text of the line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(said) = self.what.of_versions(
            &self.path,
            "HEAD",
            "a parent commit of HEAD",
            "the first parent commit of HEAD",
        ) {
            return f.write_str(&said);
        }
        write!(f, "{}: ", self.path.display())?;
        let commit = match &self.held_by {
            Holder::Head => "HEAD".to_owned(),
            Holder::Parent(parent) => format!("parent commit {parent}"),
        };
        match self.what {
            What::Line(line) => write!(f, "line {line} of ")?,
            What::View => write!(f, "the stored view of ")?,
            What::Version => write!(f, "the stored version of the policy of ")?,
            What::LineEndings => {
                return write!(
                    f,
                    "the working tree has CRLF line endings where HEAD has LF: git's \
                     line-ending conversion wrote the file so, and a record is compared byte \
                     for byte"
                );
            }
            What::Link => {
                return write!(
                    f,
                    "a symbolic link in {commit}: a record file committed as a symbolic link \
                     cannot be checked against the history; commit the file itself"
                );
            }
            // Said above.
            What::ReplacedOnNode(_)
            | What::ReplacedOnPart(_)
            | What::HoldNamesNoFormalVersion { .. }
            | What::NotClean { .. }
            | What::CleanNotChecked { .. }
            | What::Restart
            | What::PutBack
            | What::NotContinued
            | What::PolicyRemoved
            | What::Unreadable
            | What::PolicyUnread
            | What::ParentPolicyUnread
            | What::ManifestUnread
            | What::ParentManifestUnread
            | What::ParentUnreadable
            | What::VersionsUnreadable
            | What::ParentVersionsUnreadable
            | What::PoliciesUnread(_) => {
                return Ok(());
            }
            What::LinkedDirectory => {
                return write!(
                    f,
                    "a symbolic link in {commit}: a directory of records committed as a \
                     symbolic link cannot be checked against the history; commit the directory \
                     itself"
                );
            }
        }
        let (missing, place) = match self.what {
            What::View | What::Version => ("is removed or changed", "in"),
            _ => ("is missing", "from"),
        };
        match &self.held_by {
            Holder::Head => write!(f, "HEAD {missing} {place} the working tree"),
            Holder::Parent(parent) => {
                write!(f, "parent commit {parent} {missing} {place} HEAD")?;
                match self.from_working_tree {
                    FromWorkingTree::No => Ok(()),
                    FromWorkingTree::Yes => write!(f, " and {place} the working tree"),
                    FromWorkingTree::ACopy => {
                        write!(f, ", and the working tree lacks a copy of the same line")
                    }
                }
            }
        }
    }
}

/// Holds what the commits have under the records directory of the project
/// at `project_dir` against what follows them: each parent
/// commit of `HEAD` against `HEAD`, and `HEAD` against the working tree, all
/// read through `reader`. `HEAD` is held to the versions of the policy
/// against its parents as well, the signed records on parts verified
/// under `issuers`.
///
/// Returns everything that is missing, in the order of the files, then of
/// the lines, then of the commits, `HEAD` last; nothing when the check
/// holds. A history without a commit has nothing to compare.
///
/// Only record files, stored views and stored versions of the policy are
/// read from the working tree: a file the check does not
/// cover is not opened. One of those that cannot be read counts as gone.
///
/// The record lines and the stored views are compared on a reading of
/// their own, of the records directory and of nothing else, before
/// anything more is asked of the history ([`check_records`]). Everything
/// the versions of the policy need beyond it — the manifests, then the
/// policy files they name — is read afterwards, each apart. When one of
/// those readings fails, the versions of the policy alone are said not to
/// be checked ([`What::PoliciesUnread`]), stored versions included, and
/// what was compared before stands as it is.
///
/// # Errors
///
/// Returns the reason the records directory cannot be read from the
/// history; the check is then not made. Or [`Unread::Moved`], when `HEAD`
/// names another commit, or has other parents, at a later reading than at
/// the first: nothing is then reported.
pub fn check(
    project_dir: &Path,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Vec<Missing>, Unread> {
    let records = reader.committed(project_dir, &[Path::new(RECORDS_DIR)])?;
    // Compared here, before a manifest or a policy file is asked for:
    // nothing those readings give, and no failure of them, is there to
    // change what is found.
    let mut missing = stored_held(project_dir, reader, &records, Covered::Records);
    let head = records.parents.len();
    let of_versions = match with_policies(project_dir, reader, records) {
        Ok(committed) => {
            missing.extend(stored_held(
                project_dir,
                reader,
                &committed,
                Covered::Versions,
            ));
            versions_of(project_dir, reader, &committed, issuers)
        }
        Err(Unread::Moved) => return Err(Unread::Moved),
        // The versions are not held to states that were not read whole,
        // and that alone is said.
        Err(reason) => vec![(project_dir.join(MANIFEST), What::PoliciesUnread(reason))],
    };
    // Everything that was not checked is said, of `HEAD` as of a parent:
    // the evaluation that follows reads the working tree, and is not
    // relied on to say of a commit
    // what does not read in it.
    missing.extend(of_versions.into_iter().map(|(path, what)| {
        let found = Missing {
            path,
            what,
            held_by: Holder::Head,
            from_working_tree: FromWorkingTree::No,
        };
        (head, found)
    }));
    Ok(in_order(missing))
}

/// The part of [`check`] that needs the records directory alone: the
/// record lines and the stored views of each parent commit of `HEAD`
/// against `HEAD`, and of `HEAD` against the working tree, with the
/// symbolic links a commit holds where they go. Nothing of the versions of
/// the policy is read or said: neither a manifest, nor a
/// policy file, nor what a commit holds under the directory of the stored
/// versions.
///
/// It is the check of a reader that is handed what the commits hold under
/// the records directory and nothing else, as a page in the browser is.
///
/// # Errors
///
/// Returns the reason the history cannot be read; the check is then not
/// made.
pub fn check_records(project_dir: &Path, reader: &dyn ReadText) -> Result<Vec<Missing>, Unread> {
    let records = reader.committed(project_dir, &[Path::new(RECORDS_DIR)])?;
    Ok(in_order(stored_held(
        project_dir,
        reader,
        &records,
        Covered::Records,
    )))
}

/// What was found, each with the place of its commit among the parents,
/// `HEAD` last, in the order it is reported: the files, then the lines,
/// then the commits.
fn in_order(mut missing: Vec<(usize, Missing)>) -> Vec<Missing> {
    missing.sort_by(|(left_order, left), (right_order, right)| {
        (&left.path, &left.what, left_order).cmp(&(&right.path, &right.what, right_order))
    });
    missing.into_iter().map(|(_, missing)| missing).collect()
}

/// One of the two parts of what the commits hold under the records
/// directory, which are compared apart ([`stored_held`]): no file and no
/// symbolic link is of both.
#[derive(Clone, Copy)]
enum Covered {
    /// The record files and the stored views, with their directories:
    /// what is compared whatever else of the history reads. Which paths these are is told from the path alone:
    /// nothing a commit holds — its manifest least of all — is looked at.
    Records,
    /// The stored versions of the policy, with their directory: compared
    /// once the manifests are read.
    Versions,
}

impl Covered {
    /// What the file at `path` is, when it is of the part.
    fn kind(self, records_dir: &Path, path: &Path) -> Option<Kind> {
        match self {
            Covered::Records => kind_in(records_dir, path, false),
            Covered::Versions => {
                kind_in(records_dir, path, true).filter(|kind| matches!(kind, Kind::Version))
            }
        }
    }

    /// What a symbolic link at `path` stands in the place of, when that is
    /// of the part.
    fn link(self, records_dir: &Path, path: &Path) -> Option<What> {
        let of_the_records = link_of(records_dir, path, false);
        match self {
            Covered::Records => of_the_records,
            Covered::Versions if of_the_records.is_none() => link_of(records_dir, path, true),
            Covered::Versions => None,
        }
    }
}

/// What `committed` holds of `part` that is not as it was in what follows
/// it, in the project at `project_dir`: each parent commit against `HEAD`,
/// and `HEAD` against the working tree, read through `reader`; and what a
/// commit holds as a symbolic link where the part goes. Each with the
/// place of its commit among the parents, `HEAD` last.
fn stored_held(
    project_dir: &Path,
    reader: &dyn ReadText,
    committed: &Committed,
    part: Covered,
) -> Vec<(usize, Missing)> {
    let records_dir = project_dir.join(RECORDS_DIR);
    // What the working tree has at a path the history names. Only a regular
    // file is opened: a pipe in the place of a record file would be waited
    // on for ever. Anything else there counts as gone, as a file that
    // cannot be read does.
    let in_tree = |path: &Path| -> Option<Vec<u8>> {
        reader
            .is_file(path)
            .then(|| reader.read(path).ok())
            .flatten()
    };
    let mut missing = links_held(project_dir, committed, part);
    for (order, parent) in committed.parents.iter().enumerate() {
        for (path, before) in &parent.files {
            // Before anything of the working tree is read.
            let Some(kind) = part.kind(&records_dir, path) else {
                continue;
            };
            let head = committed.head.get(path).map(Vec::as_slice);
            let found = match kind {
                Kind::View | Kind::Version if head == Some(before) => Vec::new(),
                Kind::View | Kind::Version => {
                    let lacking = in_tree(path).as_deref() != Some(before);
                    vec![(kind.stored(), from_working_tree(lacking))]
                }
                Kind::Records => {
                    let before = lines(before);
                    let from_head = lost(&before, &lines(head.unwrap_or_default()));
                    if from_head.contains(&true) {
                        let tree = in_tree(path).unwrap_or_default();
                        lost_to_both(&before, &from_head, &lost(&before, &lines(&tree)))
                    } else {
                        Vec::new()
                    }
                }
            };
            missing.extend(found.into_iter().map(|(what, from_working_tree)| {
                (
                    order,
                    Missing {
                        path: path.clone(),
                        what,
                        held_by: Holder::Parent(parent.id.clone()),
                        from_working_tree,
                    },
                )
            }));
        }
    }
    for (path, before) in &committed.head {
        let Some(kind) = part.kind(&records_dir, path) else {
            continue;
        };
        let tree = in_tree(path);
        let tree = tree.as_deref();
        let found: Vec<What> = match kind {
            Kind::View | Kind::Version if tree == Some(before) => Vec::new(),
            // The same bytes but for a carriage return before each line
            // feed.
            Kind::View | Kind::Version
                if tree.map(without_carriage_returns).as_deref() == Some(before) =>
            {
                vec![What::LineEndings]
            }
            Kind::View | Kind::Version => vec![kind.stored()],
            Kind::Records => lost_to_the_working_tree(&lines(before), tree.unwrap_or_default()),
        };
        missing.extend(found.into_iter().map(|what| {
            (
                committed.parents.len(),
                Missing {
                    path: path.clone(),
                    what,
                    held_by: Holder::Head,
                    from_working_tree: FromWorkingTree::Yes,
                },
            )
        }));
    }
    missing
}

/// What `committed` and its parents hold as a symbolic link, where `part`
/// goes, each with the place of its commit among them, `HEAD` last.
fn links_held(project_dir: &Path, committed: &Committed, part: Covered) -> Vec<(usize, Missing)> {
    let records_dir = project_dir.join(RECORDS_DIR);
    let mut missing = Vec::new();
    // What a commit holds as a symbolic link, where the check looks.
    let holders = committed
        .parents
        .iter()
        .map(|parent| (Holder::Parent(parent.id.clone()), &parent.links))
        .chain([(Holder::Head, &committed.links)]);
    for (order, (held_by, links)) in holders.enumerate() {
        for path in links {
            if let Some(what) = part.link(&records_dir, path) {
                missing.push((
                    order,
                    Missing {
                        path: path.clone(),
                        what,
                        held_by: held_by.clone(),
                        from_working_tree: FromWorkingTree::No,
                    },
                ));
            }
        }
    }
    missing
}

/// `records`, what `HEAD` and each of its parents hold under the records
/// directory of the project at `project_dir`, with everything else the
/// check of the versions of the policy reads of them: the manifest of
/// each, and the policy file each manifest names, with what is at the
/// names a `..` of its path steps over.
///
/// The manifests are one reading and the policy files another, each of
/// its own: `records` was read before either, and is not read again.
///
/// # Errors
///
/// Returns the reason a reading failed: the versions of the policy are
/// then not checked, and nothing else depends on it. Or [`Unread::Moved`]
/// when a reading names other commits than `records` does.
fn with_policies(
    project_dir: &Path,
    reader: &dyn ReadText,
    mut committed: Committed,
) -> Result<Committed, Unread> {
    let manifests = reader.committed(project_dir, &[Path::new(MANIFEST)])?;
    put_together(&mut committed, manifests)?;
    // The policy file of each commit, which its manifest names: read once
    // the manifests are, and only where there is one.
    let mut policies = BTreeSet::new();
    policies_named(project_dir, &committed, &mut policies);
    if !policies.is_empty() {
        let policies: Vec<&Path> = policies.iter().map(PathBuf::as_path).collect();
        let files = reader.committed(project_dir, &policies)?;
        put_together(&mut committed, files)?;
    }
    Ok(committed)
}

/// Adds to `committed` what another reading of the history, `read`, gave
/// of the same commits.
///
/// Each reading names `HEAD` anew. One that names another commit than the
/// first did, or other parents, is of another commit, and the two are not
/// put together as one: the history moved ([`Unread::Moved`]), and the
/// check is not made. Which commit a reading names is told by the full id:
/// a short id that is longer or shorter at one reading than at another is
/// of the same commit.
fn put_together(committed: &mut Committed, read: Committed) -> Result<(), Unread> {
    let same_parents = (committed.parents.iter().map(|parent| &parent.full_id))
        .eq(read.parents.iter().map(|parent| &parent.full_id));
    if read.full_id != committed.full_id || !same_parents {
        return Err(Unread::Moved);
    }
    committed.head.extend(read.head);
    committed.links.extend(read.links);
    committed.submodules.extend(read.submodules);
    for (parent, same) in committed.parents.iter_mut().zip(read.parents) {
        parent.files.extend(same.files);
        parent.links.extend(same.links);
        parent.submodules.extend(same.submodules);
    }
    Ok(())
}

/// What of `before`, the lines `HEAD` has in a record file, the working
/// tree lacks, `now` being the content of its file.
///
/// A line the working tree has with a carriage return at its end is another
/// line, and missing. But a file git wrote with CRLF has every line so, and
/// a line each would say nothing of why: when taking each CRLF for the LF
/// git would store brings lines back, the line endings are named once for
/// the file, and only the lines that are missing even then are listed. A
/// carriage return that no line feed follows is no line ending, and is not
/// taken away: a last line that ends with one is a changed line.
fn lost_to_the_working_tree(before: &[&[u8]], now: &[u8]) -> Vec<What> {
    let listed = |lost: &[bool]| -> Vec<What> {
        (0..before.len())
            .filter(|index| lost[*index])
            .map(|index| What::Line(index + 1))
            .collect()
    };
    let lost_as_it_is = lost(before, &lines(now));
    if !lost_as_it_is.contains(&true) {
        return Vec::new();
    }
    let without = without_carriage_returns(now);
    let lost_without = lost(before, &lines(&without));
    let count = |lost: &[bool]| lost.iter().filter(|lost| **lost).count();
    if count(&lost_without) < count(&lost_as_it_is) {
        let mut found = listed(&lost_without);
        found.push(What::LineEndings);
        found
    } else {
        listed(&lost_as_it_is)
    }
}

/// What a symbolic link at `path` stands in the place of, for a path the
/// check covers: a record file, a stored view, or one of their directories.
///
/// The stored versions of the policy and their directory are covered when
/// `versions` says so.
fn link_of(records_dir: &Path, path: &Path, versions: bool) -> Option<What> {
    if path == records_dir
        || path == records_dir.join(VIEWS_DIR)
        || (versions && path == records_dir.join(POLICIES_DIR))
    {
        Some(What::LinkedDirectory)
    } else {
        kind_in(records_dir, path, versions).map(|_| What::Link)
    }
}

const fn from_working_tree(lacking: bool) -> FromWorkingTree {
    if lacking {
        FromWorkingTree::Yes
    } else {
        FromWorkingTree::No
    }
}

/// The lines of `before` that `HEAD` lacks (`from_head`), each with whether
/// the working tree lacks it too (`from_tree`, the lines it lacks).
///
/// The two were found apart, and for a line that stands several times in
/// `before` they need not have picked the same copy: `HEAD` may be said to
/// lack the second and the working tree the first. So for such a line the
/// copies are counted, and no copy in particular is said to be missing from
/// the working tree.
fn lost_to_both(
    before: &[&[u8]],
    from_head: &[bool],
    from_tree: &[bool],
) -> Vec<(What, FromWorkingTree)> {
    let mut copies: HashMap<&[u8], (usize, usize)> = HashMap::new();
    for (index, line) in before.iter().enumerate() {
        let (there, lacking) = copies.entry(line).or_default();
        *there += 1;
        *lacking += usize::from(from_tree[index]);
    }
    (0..before.len())
        .filter(|index| from_head[*index])
        .map(|index| {
            let from_working_tree = match copies[before[index]] {
                (1, _) => from_working_tree(from_tree[index]),
                (_, 0) => FromWorkingTree::No,
                _ => FromWorkingTree::ACopy,
            };
            (What::Line(index + 1), from_working_tree)
        })
        .collect()
}

/// One thing a parent of a commit of a range holds that the commit does
/// not, a symbolic link the commit holds where the check looks, or
/// one thing the commit adds or changes that the versions of the
/// policy do not allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// The short id of the commit that lacks it.
    pub commit: String,
    /// The file, by the path the core forms for it.
    pub path: PathBuf,
    /// What of the file it is, a line by its number in the parent's file.
    pub what: What,
    /// The short id of the parent commit that holds it. Empty for a
    /// symbolic link, which is the commit's own. For what the commit adds
    /// that is not held to the versions of the policy, the short ids of the
    /// parents it was held against, with `, ` between them, in the order
    /// the commit names them: the first is its first parent.
    pub parent: String,
}

impl fmt::Display for Removed {
    /// As a [`Missing`] of a parent commit, with the commit where that one
    /// has `HEAD`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parents = match self.parent.as_str() {
            "" => format!("a parent commit of commit {}", self.commit),
            one if !one.contains(", ") => format!("its parent commit {one}"),
            several => format!("one of its parent commits {several}"),
        };
        // The parents are named in the order the commit names them.
        let first = match self.parent.split_once(", ") {
            Some((first, _)) => format!("its first parent commit {first}"),
            None => parents.clone(),
        };
        let named = format!("commit {}", self.commit);
        if let Some(said) = self.what.of_versions(&self.path, &named, &parents, &first) {
            return f.write_str(&said);
        }
        let (path, parent, commit) = (self.path.display(), &self.parent, &self.commit);
        match self.what {
            What::Line(line) => write!(
                f,
                "{path}: line {line} of parent commit {parent} is missing from commit {commit}"
            ),
            What::View => write!(
                f,
                "{path}: the stored view of parent commit {parent} is removed or changed in \
                 commit {commit}"
            ),
            What::Version => write!(
                f,
                "{path}: the stored version of the policy of parent commit {parent} is removed \
                 or changed in commit {commit}"
            ),
            // Said above.
            What::ReplacedOnNode(_)
            | What::ReplacedOnPart(_)
            | What::HoldNamesNoFormalVersion { .. }
            | What::NotClean { .. }
            | What::CleanNotChecked { .. }
            | What::Restart
            | What::PutBack
            | What::NotContinued
            | What::PolicyRemoved
            | What::Unreadable
            | What::PolicyUnread
            | What::ParentPolicyUnread
            | What::ManifestUnread
            | What::ParentManifestUnread
            | What::ParentUnreadable
            | What::VersionsUnreadable
            | What::ParentVersionsUnreadable
            | What::PoliciesUnread(_) => Ok(()),
            What::Link => write!(
                f,
                "{path}: a symbolic link in commit {commit}: a record file committed as a \
                 symbolic link cannot be checked against the history; commit the file itself"
            ),
            What::LinkedDirectory => write!(
                f,
                "{path}: a symbolic link in commit {commit}: a directory of records committed \
                 as a symbolic link cannot be checked against the history; commit the directory \
                 itself"
            ),
            // Of the working tree alone, which a range does not look at.
            What::LineEndings => write!(f, "{path}: CRLF line endings"),
        }
    }
}

/// A range of the history that was read, and what its commits removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The short id of the commit the range starts after.
    pub since: String,
    /// The full id of that commit, resolved once for the whole check
    /// ([`crate::storage::Ends::since_commit`]).
    pub since_commit: String,
    /// The short id of the commit the range ends with: `HEAD`.
    pub head: String,
    /// Everything a commit of the range lacks of what a parent of it holds:
    /// the commits oldest first, and for each the files, then the lines,
    /// then the parents. Empty when the check holds.
    pub removed: Vec<Removed>,
    /// The short ids of the commits of the range that change something
    /// the check reads — under the records directory, or the manifest or a
    /// policy file a manifest of the range names: the commits a record line
    /// added in the range was added by are among them.
    pub commits: BTreeSet<String>,
}

/// Holds every commit after `since` up to `HEAD` against its parents, as
/// [`check`] holds `HEAD` against its own, for what they have under
/// the records directory of the project at `project_dir`, and for the
/// versions of the policy. `since` itself is not checked, and
/// neither is the working tree.
///
/// The commits that are read are those that change something under the
/// records directory, the manifest, or a policy file a manifest of the
/// range names, with the names a `..` of its path steps over: no other can
/// have removed a record, added one, or changed the policy.
///
/// # Errors
///
/// Returns the reason the range cannot be read: `since` names no commit or
/// is no ancestor of `HEAD`, or a commit of the range or a parent of one
/// cannot be read; or the range has other ends when its files are read
/// than when its manifests were, or `HEAD` names another commit than its
/// end when the manifest of `HEAD` is read between the two
/// ([`Unread::Moved`]). The check is then not made.
pub fn check_since(
    project_dir: &Path,
    reader: &dyn ReadText,
    issuers: &Issuers,
    since: &str,
) -> Result<Checked, RangeError> {
    let records_dir = project_dir.join(RECORDS_DIR);
    let (policies, named) = policies_of_range(project_dir, reader, since)?;
    let mut paths = vec![Path::new(RECORDS_DIR), Path::new(MANIFEST)];
    paths.extend(policies.iter().map(PathBuf::as_path));

    let mut removed = Vec::new();
    let mut commits = BTreeSet::new();
    // Each commit is compared as it is read, and only what it removed is
    // kept: the files of the range are never all in memory.
    let mut compare = |step: Step| {
        commits.insert(step.id.clone());
        let step = &step;
        let mut of_step = Vec::new();
        // What the commit itself holds as a symbolic link, where the check
        // looks: after every parent, as `HEAD` is in the check of one step.
        for path in &step.committed.links {
            if let Some(what) = link_of(&records_dir, path, true) {
                of_step.push((
                    step.committed.parents.len(),
                    Removed {
                        commit: step.id.clone(),
                        path: path.clone(),
                        what,
                        parent: String::new(),
                    },
                ));
            }
        }
        for (order, parent) in step.committed.parents.iter().enumerate() {
            for (path, before) in &parent.files {
                let Some(kind) = kind_of(&records_dir, path) else {
                    continue;
                };
                let after = step.committed.head.get(path).map(Vec::as_slice);
                let found: Vec<What> = match kind {
                    Kind::View | Kind::Version if after == Some(before) => Vec::new(),
                    Kind::View | Kind::Version => vec![kind.stored()],
                    Kind::Records => {
                        let before = lines(before);
                        let lost = lost(&before, &lines(after.unwrap_or_default()));
                        (0..before.len())
                            .filter(|index| lost[*index])
                            .map(|index| What::Line(index + 1))
                            .collect()
                    }
                };
                of_step.extend(found.into_iter().map(|what| {
                    (
                        order,
                        Removed {
                            commit: step.id.clone(),
                            path: path.clone(),
                            what,
                            parent: parent.id.clone(),
                        },
                    )
                }));
            }
        }
        let ids: Vec<&str> = step
            .committed
            .parents
            .iter()
            .map(|parent| parent.id.as_str())
            .collect();
        let of_versions = versions_of(project_dir, reader, &step.committed, issuers);
        of_step.extend(of_versions.into_iter().map(|(path, what)| {
            (
                step.committed.parents.len(),
                Removed {
                    commit: step.id.clone(),
                    path,
                    what,
                    parent: ids.join(", "),
                },
            )
        }));
        of_step.sort_by(|(left_order, left), (right_order, right)| {
            (&left.path, &left.what, left_order).cmp(&(&right.path, &right.what, right_order))
        });
        removed.extend(of_step.into_iter().map(|(_, removed)| removed));
    };
    // An error on the way leaves what was found so far unsaid: a range that
    // cannot be read is reported as that, and as nothing else.
    let ends = reader.committed_since(project_dir, &paths, since, &mut compare)?;
    // Each reading names the two ends anew. A range that has other ends
    // than the one the policy files were learned from may hold commits
    // whose policy was not read: the history moved, and what was compared
    // is not reported as a check of either range. The ends are told by
    // their full ids: the short ones are for a person to read.
    let same_ends =
        (&ends.since_commit, &ends.head_commit) == (&named.since_commit, &named.head_commit);
    if !same_ends {
        return Err(Unread::Moved.into());
    }
    Ok(Checked {
        since: ends.since,
        since_commit: ends.since_commit,
        head: ends.head,
        removed,
        commits,
    })
}

/// Which policy files the manifests of the range after `since` name, with
/// the ends of the range as they were when its manifests were read.
///
/// A commit of the range has the manifest of `HEAD`, or a commit after it
/// changes the manifest and has it as a parent's: so the manifests of
/// `HEAD` and of the commits that change it, with their parents', are all
/// there are.
fn policies_of_range(
    project_dir: &Path,
    reader: &dyn ReadText,
    since: &str,
) -> Result<(BTreeSet<PathBuf>, Ends), RangeError> {
    let mut policies = BTreeSet::new();
    let named =
        reader.committed_since(project_dir, &[Path::new(MANIFEST)], since, &mut |step| {
            policies_named(project_dir, &step.committed, &mut policies);
        })?;
    // A range without a commit has no manifest to learn a policy file
    // from, and `HEAD` is not read for one: its parents may not be there,
    // in a clone that ends at it, and no commit of the range needs them.
    // The ends are still held against those of the second reading.
    if named.since_commit == named.head_commit {
        return Ok((policies, named));
    }
    let at_head = reader.committed(project_dir, &[Path::new(MANIFEST)])?;
    // `HEAD` is named anew here: the manifest read is that of the end of
    // the range only when it is the same commit, by its full id.
    if at_head.full_id != named.head_commit {
        return Err(Unread::Moved.into());
    }
    policies_named(project_dir, &at_head, &mut policies);
    Ok((policies, named))
}

/// The files of one commit, each by the path the core forms for it.
type Files = BTreeMap<PathBuf, Vec<u8>>;

/// One state of a step, the commit or a parent of it, as the readings gave
/// it: its files and what it holds as symbolic links and as submodules, at
/// the paths that were asked for and under them.
#[derive(Clone, Copy)]
struct State<'a> {
    files: &'a Files,
    links: &'a BTreeSet<PathBuf>,
    submodules: &'a BTreeSet<PathBuf>,
}

impl State<'_> {
    /// Whether the state holds a symbolic link or a submodule at `path` or
    /// at a directory above it: what it has at `path` is then no file of
    /// its own, and is not known.
    fn holds_no_file_of_its_own_at(self, path: &Path) -> bool {
        (self.links.iter())
            .chain(self.submodules)
            .any(|held| path.starts_with(held))
    }
}

impl<'a> State<'a> {
    /// The commit `committed` is the reading of.
    const fn of(committed: &'a Committed) -> Self {
        Self {
            files: &committed.head,
            links: &committed.links,
            submodules: &committed.submodules,
        }
    }

    const fn of_parent(parent: &'a Parent) -> Self {
        Self {
            files: &parent.files,
            links: &parent.links,
            submodules: &parent.submodules,
        }
    }
}

/// What the manifest of a state names as the policy of the project.
enum Named {
    /// Nothing, in a state that holds no project: it has no manifest.
    NoProject,
    /// Nothing: its manifest has no `[policy]`.
    Nothing,
    /// A file inside the project.
    Inside {
        /// Its path from the project directory, each `..` taken with the
        /// name before it: the one path the commit is asked for.
        file: PathBuf,
        /// The paths a `..` stepped back over, from the project directory:
        /// `sub` of `sub/../project.inkapolicy`. Each must be a directory
        /// for the path to lead to the file.
        stepped_over: Vec<PathBuf>,
    },
    /// A path that does not stay inside the project directory, or names
    /// the directory itself: the history of the project does not hold it.
    Elsewhere,
}

/// What the manifest of `state` names as the policy, in the project at
/// `project_dir`.
///
/// A state without a manifest holds no project, and names no policy: that
/// is a fact the commit gives whole. A manifest the state holds and that
/// does not read is another thing ([`NotRead::Manifest`]): a symbolic link,
/// a submodule, a directory, whatever is below it, bytes that
/// are not UTF-8, or a text that does not read as a manifest
/// ([`parse_manifest`]). The version of inka a manifest names is not held
/// against the one that runs: a commit is read by the inka that runs.
///
/// The path is taken from the project directory, and a `..` in it steps
/// back over the name before it: `sub/../project.inkapolicy` is
/// `project.inkapolicy`. That is the file the loader reads
/// ([`crate::project`]) where the name stepped over is a directory. Where
/// the commit holds a symbolic link there, the loader follows the link
/// before it steps back, and reads another file; where it holds a file
/// there, the loader cannot step through it, and reads none. The names
/// stepped over are given, and [`held_of`] holds them against the links,
/// the submodules and the files of the state. Only the names are read here, since a
/// commit is asked for one path and follows no link.
fn policy_named(project_dir: &Path, state: State) -> Result<Named, NotRead> {
    let at = project_dir.join(MANIFEST);
    let Some(manifest) = state.files.get(&at) else {
        // Something else than a file where the manifest goes: a symbolic
        // link, a submodule, or a directory, which a commit holds by what
        // is below it, files, symbolic links or submodules.
        let file_below =
            (state.files.range(at.clone()..).next()).is_some_and(|(path, _)| path.starts_with(&at));
        let there_or_below = |held: &BTreeSet<PathBuf>| {
            (held.range(at.clone()..).next()).is_some_and(|path| path.starts_with(&at))
        };
        return if file_below || there_or_below(state.links) || there_or_below(state.submodules) {
            Err(NotRead::Manifest)
        } else {
            Ok(Named::NoProject)
        };
    };
    let text = std::str::from_utf8(manifest).map_err(|_| NotRead::Manifest)?;
    let manifest = parse_manifest(text).map_err(|_| NotRead::Manifest)?;
    let Some(policy) = manifest.policy else {
        return Ok(Named::Nothing);
    };
    let mut file = PathBuf::new();
    let mut stepped_over = Vec::new();
    for name in policy.file.components() {
        match name {
            Component::Normal(name) => file.push(name),
            Component::CurDir => {}
            Component::ParentDir if !file.as_os_str().is_empty() => {
                stepped_over.push(file.clone());
                file.pop();
            }
            _ => return Ok(Named::Elsewhere),
        }
    }
    Ok(if file.as_os_str().is_empty() {
        Named::Elsewhere
    } else {
        Named::Inside { file, stepped_over }
    })
}

/// Adds to `policies` what is asked of the history for the policy files
/// the manifests of `committed` name, that of the commit and those of its
/// parents: each file, and each name a `..` of its path steps over, which
/// is asked so that a symbolic link or a file the commit holds there is
/// seen.
fn policies_named(project_dir: &Path, committed: &Committed, policies: &mut BTreeSet<PathBuf>) {
    let states = committed
        .parents
        .iter()
        .map(State::of_parent)
        .chain([State::of(committed)]);
    for state in states {
        if let Ok(Named::Inside { file, stepped_over }) = policy_named(project_dir, state) {
            policies.insert(file);
            policies.extend(stepped_over);
        }
    }
}

/// What a state is to the check of the versions of the policy: the one
/// place that says so ([`held_of`]). Either everything the check reads of
/// the state is read, or the state is not read, and a step it is part of
/// is said not to be checked. "No policy" is never put in the place of
/// "the policy could not be read".
enum Held {
    /// Everything the check reads of the state is read.
    Read {
        /// How the versions stand in it; `None` in a state without a
        /// manifest, which holds no project.
        standing: Option<Standing>,
        /// Whether its manifest names a policy. One that names none is a
        /// state without a policy.
        names_a_policy: bool,
    },
    /// Something the check reads of the state cannot be read: each thing
    /// that is not, once.
    NotRead(Vec<NotRead>),
}

/// What of a state does not read, so that how the versions stand in it is
/// not known.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NotRead {
    /// Its manifest, which it holds: whether it has a policy is not known.
    Manifest,
    /// The policy file its manifest names: the state cannot supply it. A
    /// manifest that names none is another thing, a state without a
    /// policy.
    Policy,
    /// Its record lines, or a symbolic link or a submodule it holds where
    /// a record file, a stored version or one of their directories goes.
    Records,
    /// Its stored versions.
    Versions,
}

impl NotRead {
    /// Every one, in the order they are said of a step.
    const ALL: [Self; 4] = [Self::Manifest, Self::Policy, Self::Records, Self::Versions];

    /// What is said of a step for it, with the file it is said with, in
    /// the project at `project_dir`: of the commit of the step, or of a
    /// parent of it (`of_a_parent`).
    fn said(self, project_dir: &Path, of_a_parent: bool) -> (PathBuf, What) {
        match (self, of_a_parent) {
            (Self::Manifest, false) => (project_dir.join(MANIFEST), What::ManifestUnread),
            (Self::Manifest, true) => (project_dir.join(MANIFEST), What::ParentManifestUnread),
            (Self::Policy, false) => (project_dir.join(MANIFEST), What::PolicyUnread),
            (Self::Policy, true) => (project_dir.join(MANIFEST), What::ParentPolicyUnread),
            (Self::Records, false) => (project_dir.join(RECORDS_DIR), What::Unreadable),
            (Self::Records, true) => (project_dir.join(RECORDS_DIR), What::ParentUnreadable),
            (Self::Versions, false) => (
                project_dir.join(RECORDS_DIR).join(POLICIES_DIR),
                What::VersionsUnreadable,
            ),
            (Self::Versions, true) => (
                project_dir.join(RECORDS_DIR).join(POLICIES_DIR),
                What::ParentVersionsUnreadable,
            ),
        }
    }
}

impl Held {
    /// How the versions stand in the state, when it holds a project and
    /// is read.
    fn standing(&self) -> Option<&Standing> {
        match self {
            Held::Read { standing, .. } => standing.as_ref(),
            Held::NotRead(_) => None,
        }
    }

    /// Whether the commit takes the policy away: it has none, and one of
    /// `parents` has a policy in its file and a formal version.
    /// Said of this step only: the parent of the next has no policy.
    fn takes_the_policy_from(&self, parents: &[Option<Standing>]) -> bool {
        self.has_no_policy()
            && parents
                .iter()
                .flatten()
                .any(|parent| parent.file().is_some() && !parent.formal().is_empty())
    }

    /// Whether the state has no policy: it has no manifest, or its
    /// manifest names none. Never a state that is not read.
    fn has_no_policy(&self) -> bool {
        matches!(
            self,
            Held::Read {
                names_a_policy: false,
                ..
            }
        )
    }
}

/// What `state` is to the check of the versions, in the project at
/// `project_dir`: the one classification of a state, for a commit and for
/// a parent alike (`docs/en/design/spec.md` → Evaluation semantics, What
/// is read of a commit).
///
/// What is read, in this order, and each from the state or not at all,
/// never from the working tree: the manifest; the
/// path of the policy file it names; the policy file; the records on parts,
/// verified under `issuers`, and the stored versions. Which version is
/// formal is read from the last three.
fn held_of(project_dir: &Path, state: State, issuers: &Issuers) -> Held {
    let policy = match policy_named(project_dir, state) {
        Err(not_read) => return Held::NotRead(vec![not_read]),
        Ok(Named::NoProject) => {
            return Held::Read {
                standing: None,
                names_a_policy: false,
            };
        }
        Ok(Named::Nothing) => None,
        Ok(Named::Elsewhere) => return Held::NotRead(vec![NotRead::Policy]),
        Ok(Named::Inside { file, stepped_over }) => {
            // A link the state holds at a name a `..` steps over leads the
            // loader to another file than the one asked for here, and a
            // file it holds there is no directory to step back from: the
            // loader opens nothing through it. A name that is a submodule
            // of the state, or lies inside one, is not read at all: what
            // is there is not known.
            let through_no_directory = stepped_over.iter().any(|name| {
                let name = project_dir.join(name);
                state.holds_no_file_of_its_own_at(&name) || state.files.contains_key(&name)
            });
            // A file the state holds as a symbolic link is not among its
            // files, and neither is one it does not hold.
            let text = (state.files.get(&project_dir.join(file)))
                .filter(|_| !through_no_directory)
                .and_then(|text| std::str::from_utf8(text).ok());
            match text {
                Some(text) => Some(text),
                None => return Held::NotRead(vec![NotRead::Policy]),
            }
        }
    };
    let records = match read_store(project_dir, state, issuers) {
        Ok(records) => records,
        Err(not_read) => return Held::NotRead(not_read),
    };
    // A text that does not read as a policy is no version, and is not
    // passed over as a state without a policy file is.
    match Standing::of(policy, &records) {
        Some(standing) => Held::Read {
            standing: Some(standing),
            names_a_policy: policy.is_some(),
        },
        None => Held::NotRead(vec![NotRead::Policy]),
    }
}

/// The records on parts and the stored versions of `state`, as the store
/// of a project is read: each record once, in the order of the
/// files and of their lines.
///
/// An error when one of them does not read, which says what does not, the
/// record lines ([`NotRead::Records`]), the stored versions
/// ([`NotRead::Versions`]) or both, each once.
///
/// - A record line does not read when it is not UTF-8 or is no record; and,
///   for a record on a part, as the loader of a checkout holds every
///   record ([`crate::records::load_lines_with`]), when its reviewer is
///   not the one its file is named after, or when it does not verify under
///   `issuers`. Each record on a part is verified before it is counted
///   once: its id does not cover its signature, so a copy that does not
///   verify is not passed over for one that does.
/// - A stored version does not read when it is not UTF-8 or does not hash
///   to its name.
/// - A symbolic link or a submodule where one of them goes, or one of
///   their directories, is said with the record lines, and nothing is read
///   ([`is_of_the_store`]).
fn read_store(
    project_dir: &Path,
    state: State,
    issuers: &Issuers,
) -> Result<Records, Vec<NotRead>> {
    let records_dir = project_dir.join(RECORDS_DIR);
    let of_the_store = |path: &PathBuf| is_of_the_store(&records_dir, path);
    if (state.links.iter())
        .chain(state.submodules)
        .any(of_the_store)
    {
        return Err(vec![NotRead::Records]);
    }
    let mut seen = HashSet::new();
    let mut parts = Vec::new();
    let mut versions = Vec::new();
    let (mut lines_read, mut versions_read) = (true, true);
    for (path, content) in state.files {
        match kind_of(&records_dir, path) {
            Some(Kind::Records) => match parts_of(path, content, issuers) {
                Some(records) => {
                    parts.extend((records.into_iter()).filter(|record| seen.insert(record.id())));
                }
                None => lines_read = false,
            },
            Some(Kind::Version)
                if path.parent() == Some(&records_dir.join(POLICIES_DIR))
                    && path
                        .extension()
                        .is_some_and(|extension| extension == POLICY_EXTENSION) =>
            {
                let read = std::str::from_utf8(content)
                    .ok()
                    .map(|text| (canonical::version_hash(text), text))
                    .filter(|(hash, _)| version_file(&records_dir, *hash) == *path);
                match read {
                    Some((hash, text)) => versions.push((hash, text.to_owned())),
                    None => versions_read = false,
                }
            }
            _ => {}
        }
    }
    let not_read: Vec<NotRead> = [
        (!lines_read).then_some(NotRead::Records),
        (!versions_read).then_some(NotRead::Versions),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !not_read.is_empty() {
        return Err(not_read);
    }
    Ok(Records {
        nodes: Vec::new(),
        parts,
        versions,
    })
}

/// Whether `path` is where the check of the versions reads the store of a
/// state: a record file, a stored version, or one of their directories.
///
/// A stored view and the directory of the stored views are not: what a
/// state holds there is of the comparison of the record lines and the
/// stored views ([`link_of`]), which says of a symbolic link there what it
/// says, and no version is read from it.
fn is_of_the_store(records_dir: &Path, path: &Path) -> bool {
    path == records_dir
        || path == records_dir.join(POLICIES_DIR)
        || matches!(
            kind_of(records_dir, path),
            Some(Kind::Records | Kind::Version)
        )
}

/// The records on parts of the record file at `path`, whose bytes are
/// `content`, in the order of its lines, copies included, each verified
/// under `issuers`; `None` when a line of the file does not read
/// ([`read_store`]).
fn parts_of(path: &Path, content: &[u8], issuers: &Issuers) -> Option<Vec<PartRecord>> {
    // The reviewer a file is named after, as the loader of a checkout
    // takes it.
    let owner = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut parts = Vec::new();
    for line in lines(content) {
        let line = std::str::from_utf8(line).ok()?;
        if let Recorded::Part(record) = Recorded::from_line(line).ok()? {
            // The file is the reviewer's whatever the case either is in.
            if !same_name(record.reviewer(), &owner) {
                return None;
            }
            parts.push(record.verified(issuers).ok()?);
        }
    }
    Some(parts)
}

/// [`versions_held`] for the commit `committed` is the reading of, held
/// against its parents as that reading gives them. What more is read of
/// the commit, for an acceptance held to `eval-clean`, is read through
/// `reader` from the commit of that id ([`ReadText::tree_at`]).
fn versions_of(
    project_dir: &Path,
    reader: &dyn ReadText,
    committed: &Committed,
    issuers: &Issuers,
) -> Vec<(PathBuf, What)> {
    let parents: Vec<State> = committed.parents.iter().map(State::of_parent).collect();
    let tree = |paths: &[&Path], limit: Option<usize>| match limit {
        Some(limit) => reader.tree_at_within(project_dir, paths, &committed.full_id, limit),
        None => reader.tree_at(project_dir, paths, &committed.full_id),
    };
    versions_held(project_dir, State::of(committed), &parents, issuers, &tree)
}

/// What the commit `head` adds or changes that the versions of the policy
/// do not allow, held against `parents`, its parent commits: each with the
/// file it is in. Nothing when the commit holds no project.
///
/// A step one of whose states is not read ([`Held::NotRead`]) is said not
/// to be checked, once for each thing that is not read: of the commit
/// itself, and then nothing else is said of its versions; or of its parents,
/// and the step is still held to the parents that read, for what those
/// parents establish by themselves ([`established`]).
fn versions_held(
    project_dir: &Path,
    head: State,
    parents: &[State],
    issuers: &Issuers,
    tree: &ReadTree<'_>,
) -> Vec<(PathBuf, What)> {
    let commit = held_of(project_dir, head, issuers);
    if let Held::NotRead(not_read) = commit {
        return (not_read.into_iter())
            .map(|not_read| not_read.said(project_dir, false))
            .collect();
    }
    let before: Vec<Held> = parents
        .iter()
        .map(|state| held_of(project_dir, *state, issuers))
        .collect();
    // A parent that is not read is not one without a policy: what was
    // formal in it is not known.
    let mut found: Vec<(PathBuf, What)> = NotRead::ALL
        .into_iter()
        .filter(|not_read| {
            before
                .iter()
                .any(|held| matches!(held, Held::NotRead(parent) if parent.contains(not_read)))
        })
        .map(|not_read| not_read.said(project_dir, true))
        .collect();
    let read: Vec<bool> = (before.iter())
        .map(|held| matches!(held, Held::Read { .. }))
        .collect();
    let before: Vec<Option<Standing>> =
        before.iter().map(|held| held.standing().cloned()).collect();
    let mut broken = Vec::new();
    if commit.takes_the_policy_from(&before) {
        broken.push((project_dir.join(MANIFEST), What::PolicyRemoved));
    }
    if let Some(standing) = commit.standing() {
        broken.extend(versions_of_step(
            project_dir,
            head,
            parents,
            standing,
            &before,
        ));
    }
    found.extend(established(broken, &read));
    found.extend(clean_held(project_dir, head, parents, issuers, tree));
    found
}

/// A reading of more of the commit of a step than every step is read for:
/// what it holds at the paths given, paths inside the project
/// ([`ReadText::tree_at`]), and, with a limit, with the content of no file
/// longer than it read ([`ReadText::tree_at_within`]).
type ReadTree<'a> = dyn Fn(&[&Path], Option<usize>) -> Result<Tree, Unread> + 'a;

/// The part `current` of a policy, as a record names it.
const CURRENT: &str = "current";

/// The name of the file that stands, for the loader, under a directory of
/// a commit that was not entered ([`evaluated_of`]).
const NOT_ENTERED: &str = ".not-entered";

/// The directory of the argument of a project, by its path inside it.
const ARGUMENT_DIR: &str = "argument";

/// What the commit `head` adds that is held to `eval-clean`
/// (`docs/en/design/policy-language.md` → `eval-clean`), `parents` being
/// its parent commits: each acceptance of the part `current` it adds that
/// names a version, stored in the commit, whose rule on `current` asks
/// `eval-clean`, while the commit does not pass the evaluation under that
/// version ([`What::NotClean`]), or cannot be evaluated
/// ([`What::CleanNotChecked`]). The commit is one that reads
/// ([`Held::Read`]). An acceptance is added when no parent holds the
/// record, in whichever file and on whichever line ([`parts_held`]).
///
/// The evaluation trusts such an acceptance as it is recorded, so the
/// step that adds one is where it is verified: one written by hand, or by
/// a tool that did not evaluate, fails here. What is evaluated is the
/// commit itself and nothing of the working tree: its argument, its
/// values and its evidence, read by `tree` only when the commit adds such
/// an acceptance, and its records and stored versions, with the version
/// the acceptance names in the place of the policy in its file
/// ([`crate::clean`]).
fn clean_held(
    project_dir: &Path,
    head: State,
    parents: &[State],
    issuers: &Issuers,
    tree: &ReadTree<'_>,
) -> Vec<(PathBuf, What)> {
    let records_dir = project_dir.join(RECORDS_DIR);
    // The acceptances of `current` the commit adds, each with the version
    // it names: found from the lines alone, so that a step without one,
    // which is nearly every step, reads nothing more.
    let mut added_on_current = Vec::new();
    for (path, content) in head.files {
        if !matches!(kind_of(&records_dir, path), Some(Kind::Records)) {
            continue;
        }
        let lines = lines(content);
        let added = added_by(&lines, path, parents);
        for (index, line) in lines.iter().enumerate() {
            if !added[index] {
                continue;
            }
            let Some(Recorded::Part(record)) = std::str::from_utf8(line)
                .ok()
                .and_then(|line| Recorded::from_line(line).ok())
            else {
                continue;
            };
            if record.label() != Label::Accept || record.part().to_string() != CURRENT {
                continue;
            }
            if let Some(named) = record.policy_version() {
                added_on_current.push((path.clone(), index + 1, named, record.id()));
            }
        }
    }
    // The line is added; the acceptance is, when no parent has the record.
    // A record may be written again, on a line of its own, and the store
    // keeps it once: it was checked in the step that added it, and is
    // trusted as every record of an earlier commit is.
    if !added_on_current.is_empty() {
        let in_a_parent = parts_held(&records_dir, parents);
        added_on_current.retain(|(_, _, _, id)| !in_a_parent.contains(id));
    }
    if added_on_current.is_empty() {
        return Vec::new();
    }
    // The versions are those the commit stores, as its standing was read
    // from them, and the one in its policy file, whether it stores a copy
    // of that one or not. A version that is neither counts toward nothing
    // in the commit, and holds the acceptance to nothing.
    let Ok(store) = read_store(project_dir, head, issuers) else {
        return Vec::new();
    };
    let file = file_of(project_dir, head);
    let asked: Vec<_> = (added_on_current.into_iter())
        .filter_map(|(path, line, named, _)| {
            let asking = crate::clean::asking(&store, file.as_ref(), named).ok()??;
            Some((path, line, asking))
        })
        .collect();
    if asked.is_empty() {
        return Vec::new();
    }
    match evaluated_of(project_dir, head, issuers, tree) {
        Ok((argument, records)) => (asked.into_iter())
            .filter_map(|(path, line, asking)| {
                let summary = asking.passes(&argument, &records).err()?.summary;
                Some((path, What::NotClean { line, summary }))
            })
            .collect(),
        Err(why) => (asked.into_iter())
            .map(|(path, line, _)| {
                let why = why.clone();
                (path, What::CleanNotChecked { line, why })
            })
            .collect(),
    }
}

/// The policy in the file of the commit `head`, in its canonical form;
/// `None` when its manifest names none, or the file does not read as a
/// policy.
fn file_of(project_dir: &Path, head: State) -> Option<canonical::Canonical> {
    let Ok(Named::Inside { file, .. }) = policy_named(project_dir, head) else {
        return None;
    };
    let path = project_dir.join(file);
    let text = std::str::from_utf8(head.files.get(&path)?).ok()?;
    let mut map = crate::source::SourceMap::new();
    let parse = crate::policy::parse(map.add_file(path, text.to_owned()), text);
    (parse.errors.is_empty()).then(|| canonical::canonical(&parse.policy))
}

/// What an evaluation reads of the commit `head`, in the project at
/// `project_dir`: its argument, with its values and its evidence, and its
/// records, verified under `issuers`. The manifest, the policy file and
/// the records are those the step was read with; the directory of the
/// argument and the values and evidence files the manifest names are read
/// by `tree`, from the same commit, and then the images the figures of
/// that argument name.
///
/// An error, in the words a step is said not to be checked with, when
/// something of it cannot be read from the commit: a reading that fails,
/// as for a file that is not in the repository; a values or evidence file
/// named by a path that is absolute or has a `..`, which a commit is not
/// asked for; a symbolic link or a submodule where one of them goes,
/// which a commit does not hold the content of; or files that do not load
/// as a project, an evidence file the commit does not hold among them.
/// The working tree is never read in the place of the commit.
fn evaluated_of(
    project_dir: &Path,
    head: State,
    issuers: &Issuers,
    tree: &ReadTree<'_>,
) -> Result<(Argument, Records), String> {
    let manifest_text = (head.files.get(&project_dir.join(MANIFEST)))
        .and_then(|manifest| std::str::from_utf8(manifest).ok())
        .ok_or_else(|| "its manifest cannot be read".to_owned())?;
    let manifest =
        parse_manifest(manifest_text).map_err(|_| "its manifest cannot be read".to_owned())?;
    let named = (manifest.values.files.iter())
        .chain(manifest.evidence.iter().flat_map(|section| &section.files));
    let mut paths = vec![PathBuf::from(ARGUMENT_DIR)];
    for file in named {
        let mut inside = PathBuf::new();
        for name in file.components() {
            match name {
                Component::Normal(name) => inside.push(name),
                Component::CurDir => {}
                _ => {
                    return Err(format!(
                        "its manifest names `{}`, a path that is absolute or has a `..`, which \
                         is not read from a commit",
                        file.display()
                    ));
                }
            }
        }
        paths.push(inside);
    }
    let asked: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let read = tree(&asked, None).map_err(|reason| {
        format!(
            "its argument, its values or its evidence cannot be read from the history: {reason}"
        )
    })?;
    // The images of the figures, which only the argument files name: the
    // core checks each when the project loads. One the commit does not
    // hold is said by the loader, as a file that is missing.
    let argument_dir = project_dir.join(ARGUMENT_DIR);
    let images: Vec<PathBuf> = crate::items::figure_files(
        (read.files.iter())
            .filter(|(path, _)| {
                path.starts_with(&argument_dir)
                    && path
                        .extension()
                        .is_some_and(|extension| extension == "inka")
            })
            .map(|(_, content)| content.as_slice()),
    )
    .into_iter()
    .map(PathBuf::from)
    .collect();
    let mut read = read;
    if !images.is_empty() {
        let asked: Vec<&Path> = images.iter().map(PathBuf::as_path).collect();
        // No more of an image is read than a figure may hold: a commit may
        // name any file of the repository as one.
        let limit = crate::items::MAX_IMAGE_BYTES;
        let more = tree(&asked, Some(limit)).map_err(|reason| {
            format!("the images of its figures cannot be read from the history: {reason}")
        })?;
        read.files.extend(more.files);
        // A file that is longer was not read. The loader is handed one byte
        // more than an image may have in its place, and no byte of the
        // file: it says that the file is too large, as it does of the file
        // on the disk, and looks at nothing else of it.
        for path in more.too_long {
            read.files.insert(path, vec![0; limit + 1]);
        }
        // A directory was not entered. The loader is handed an empty file
        // under it, which makes the path one that lists for it too, and it
        // says of it what it says of a directory on the disk.
        for path in more.directories {
            read.files.insert(path.join(NOT_ENTERED), Vec::new());
        }
        read.links.extend(more.links);
        read.submodules.extend(more.submodules);
    }
    if let Some(path) = read.links.iter().chain(&read.submodules).next() {
        let path = path.strip_prefix(project_dir).unwrap_or(path);
        return Err(format!(
            "it holds a symbolic link or a submodule at `{}`, which is not read from a commit",
            path.display()
        ));
    }
    // Each file by one name, without the `.` a project directory may be
    // written with: the loaders compare the names they form with those
    // they are given.
    let plain = |path: &Path| -> PathBuf {
        (path.components())
            .filter(|name| !matches!(name, Component::CurDir))
            .collect()
    };
    let reader = InMemory::new();
    for (path, content) in head.files.iter().chain(&read.files) {
        reader.put(plain(path), content.clone());
    }
    // The commit is evaluated by the inka that runs, whichever version its
    // manifest names, as every other part of this check reads a commit:
    // the manifest is given to the loader without that key.
    reader.put(
        plain(&project_dir.join(MANIFEST)),
        without_the_version(manifest_text),
    );
    let project_dir = &plain(project_dir);
    let argument = load_argument_with(project_dir, &reader).map_err(|rejected| {
        format!(
            "what it holds does not load as a project: {}",
            (rejected.diagnostics.errors.first())
                .map_or_else(|| rejected.cause.to_string(), |error| error.message.clone())
        )
    })?;
    let records = records::load_with(&project_dir.join(RECORDS_DIR), &reader, issuers)
        .map_err(|error| format!("its records do not load: {error}"))?;
    Ok((argument, records))
}

/// The manifest `text` without the version of inka it names
/// (`[project] inka-version`), and nothing else of it changed in meaning: a
/// commit is read by the inka that runs, and the loader of a project holds
/// a manifest to the version it names. A text that is not a TOML table is
/// returned as it is, and does not load.
fn without_the_version(text: &str) -> String {
    let Ok(mut manifest) = text.parse::<toml::Table>() else {
        return text.to_owned();
    };
    let pinned = (manifest.get_mut("project"))
        .and_then(toml::Value::as_table_mut)
        .and_then(|project| project.remove("inka-version"));
    match pinned {
        Some(_) => manifest.to_string(),
        None => text.to_owned(),
    }
}

/// What of `broken` is reported: everything a step breaks of the rules of
/// the versions, as it was found against the parents that were read, `read`
/// saying of each parent of the step whether it was.
///
/// This is the one place that says what a parent that is not read takes
/// from the check of a step. Each finding is reported only when every
/// parent it rests on ([`What::rests_on`]) was read: one that says "no
/// parent has it" is not said while a parent that may have it is not read,
/// and one that a parent that was read establishes by itself is said
/// whatever the others are. What is left out is covered by the line that
/// says the step was not checked.
///
/// A policy that does not continue from the one in force is said of a step
/// that is neither reported as a restart nor as a version put back, which
/// are said as those alone.
fn established(broken: Vec<(PathBuf, What)>, read: &[bool]) -> Vec<(PathBuf, What)> {
    let mut reported: Vec<(PathBuf, What)> = (broken.into_iter())
        .filter(|(_, what)| match what.rests_on() {
            Some(RestsOn::OneParent) | None => true,
            Some(RestsOn::TheFirstParent) => read.first().is_none_or(|read| *read),
            Some(RestsOn::EveryParent) => read.iter().all(|read| *read),
        })
        .collect();
    let said_alone =
        (reported.iter()).any(|(_, what)| matches!(what, What::Restart | What::PutBack));
    reported.retain(|(_, what)| !(said_alone && *what == What::NotContinued));
    reported
}

/// [`versions_held`] for a commit that holds a project and reads: `standing` is how
/// the versions stand in it, and `before` how they stand in each of its
/// parents, `None` for one in which that is not read.
///
/// Everything the step breaks as the parents that were read show it, each
/// thing by itself: which of it is reported, where a parent is not read,
/// is said in one place ([`established`]), and not here.
fn versions_of_step(
    project_dir: &Path,
    head: State,
    parents: &[State],
    standing: &Standing,
    before: &[Option<Standing>],
) -> Vec<(PathBuf, What)> {
    let records_dir = project_dir.join(RECORDS_DIR);
    let mut found = Vec::new();
    // Whether `named` has been replaced in a commit, as that commit alone
    // says it: a formal version of it rests on `named`, or its version in
    // the file is formal, by a restart that left `named` behind.
    let replaced_in =
        |named: &str, commit: &Standing| commit.replaced(named) || commit.left_behind(named);
    // Of a merge, one parent is enough to fail: a parent that was left
    // behind, an old commit among them, does not let through what the
    // other does not.
    let replaced_in_a_parent = |named: &str| {
        before
            .iter()
            .flatten()
            .any(|parent| replaced_in(named, parent))
    };

    let held_before = || parts_held(&records_dir, parents);
    let mut parts_before: Option<Vec<RecordId>> = None;

    for (path, content) in head.files {
        if !matches!(kind_of(&records_dir, path), Some(Kind::Records)) {
            continue;
        }
        let lines = lines(content);
        let added = added_by(&lines, path, parents);
        for (index, line) in lines.iter().enumerate() {
            if !added[index] {
                continue;
            }
            let Some(record) = std::str::from_utf8(line)
                .ok()
                .and_then(|line| Recorded::from_line(line).ok())
            else {
                continue;
            };
            // A record that names no version claims the roles of none. The
            // version is compared as the digest it is, written as every
            // version is named here: a record may spell its hex digits in
            // either case, and names the same version with both.
            let what = match &record {
                Recorded::Node(record) => record.policy_version().and_then(|named| {
                    let named = named.to_string();
                    // In both: a step that replaces the policy may add
                    // records written under the one of its parent. A commit
                    // without a parent is held to itself.
                    (replaced_in(&named, standing)
                        && (before.is_empty() || replaced_in_a_parent(&named)))
                    .then_some(What::ReplacedOnNode(index + 1))
                }),
                Recorded::Part(record) => {
                    let named = record.policy_version().map(|named| named.to_string());
                    let replaced = (named.as_deref())
                        .is_some_and(replaced_in_a_parent)
                        .then_some(What::ReplacedOnPart(index + 1));
                    replaced.or_else(|| {
                        // The line is added; the hold is, when no parent
                        // has the record. A record may be written again,
                        // on a line of its own, and the store keeps it
                        // once: a hold that was placed while no formal
                        // version had the part is not placed anew by that.
                        let part = names_no_formal_version(record, standing, before)?;
                        let in_a_parent = parts_before.get_or_insert_with(held_before);
                        (!in_a_parent.contains(&record.id())).then(|| {
                            What::HoldNamesNoFormalVersion {
                                line: index + 1,
                                part,
                            }
                        })
                    })
                }
            };
            found.extend(what.map(|what| (path.clone(), what)));
        }
    }

    // The version in the file, once it is formal. One that is not formal
    // yet is a proposal, and is held to nothing: it is held, to the version
    // in force in the first parent as well, in the step that makes it
    // formal. A parent without a formal
    // version says nothing of it: a first version has none before it.
    let with_a_formal_version: Vec<&Standing> = before
        .iter()
        .flatten()
        .filter(|parent| !parent.formal().is_empty())
        .collect();
    if let Some(version) = standing.formal_file() {
        let policy = || match policy_named(project_dir, head) {
            Ok(Named::Inside { file, .. }) => project_dir.join(file),
            _ => project_dir.join(MANIFEST),
        };
        // It is formal by acceptances that reach back to nothing that is
        // formal in a parent. Of a merge, one parent is enough to reach: a
        // version that rests on what the merged branch had is no restart,
        // and is held to the first parent below.
        let reaches = |parent: &&Standing| {
            parent
                .formal()
                .iter()
                .any(|formal| formal == version || standing.rests_on(version, formal))
        };
        // Of the parents that were read: it is reported when those are
        // all the parents.
        let restart =
            !with_a_formal_version.is_empty() && !with_a_formal_version.iter().any(reaches);
        if restart {
            found.push((policy(), What::Restart));
        }
        // A merge with an old commit, as any other step, puts no version
        // back that a parent has replaced.
        if replaced_in_a_parent(version) {
            found.push((policy(), What::PutBack));
        }
        // The first parent alone says which version is in force, in a
        // merge as in any other step: the version of the commit is that
        // one, or rests on it by the acceptances the commit has. A first
        // parent that is not read, or holds no project, says nothing;
        // one that is not read has the step said not to be checked.
        let first = before.first().and_then(Option::as_ref);
        let continued = first.is_none_or(|first| {
            let in_force = first.in_force();
            in_force.is_empty()
                || in_force
                    .iter()
                    .any(|in_force| *in_force == version || standing.rests_on(version, in_force))
        });
        if !continued {
            found.push((policy(), What::NotContinued));
        }
    }
    found
}

/// The part `record` is on, when it is a hold on a part that names no
/// formal version while a formal version has a part of that name:
/// `standing` is how the versions stand in the commit that has it, and
/// `before` how they stand in each parent of the commit.
///
/// A hold that names no formal version lets no version stay: it keeps out
/// every version that has the part, the one in force among them. Where a
/// formal version has a part of that name — in the commit, or in a parent,
/// where the hold itself has not taken it out yet — the recording names a
/// version, but for a restart, and such a hold was written past it. A
/// version is formal for a hold as the evaluation reads the hold: by its
/// acceptances.
fn names_no_formal_version(
    record: &PartRecord,
    standing: &Standing,
    before: &[Option<Standing>],
) -> Option<String> {
    if record.label() != Label::Hold {
        return None;
    }
    let names_a_formal_version = record
        .policy_version()
        .is_some_and(|named| standing.is_formal_by_its_acceptances(&named.to_string()));
    let part = record.part().to_string();
    let a_formal_version_has_it = standing.a_formal_version_has(&part)
        || (before.iter().flatten()).any(|parent| parent.a_formal_version_has(&part));
    (!names_a_formal_version && a_formal_version_has_it).then_some(part)
}

/// The records on parts that `parents`, the parents of a commit, hold, by
/// their identity, in whichever record file: a line of the commit that is
/// one of these records is that record written again, which changes
/// nothing of the state.
fn parts_held(records_dir: &Path, parents: &[State]) -> Vec<RecordId> {
    (parents.iter())
        .flat_map(|parent| parent.files)
        .filter(|(path, _)| matches!(kind_of(records_dir, path), Some(Kind::Records)))
        .flat_map(|(_, content)| lines(content))
        .filter_map(|line| std::str::from_utf8(line).ok())
        .filter_map(|line| match Recorded::from_line(line) {
            Ok(Recorded::Part(record)) => Some(record.id()),
            _ => None,
        })
        .collect()
}

/// For each of `lines`, the lines of the record file at `path` in a
/// commit, whether the commit adds it: no parent has it, `parents` being
/// what each parent of the commit holds. A line that a merge takes from one
/// of its parents was added, and checked, in the step that wrote it.
///
/// That no parent has a line is said of every parent, by the bytes of its
/// file, whether its record lines read as records or not. A parent that
/// holds a symbolic link or a submodule at the file or at a directory
/// above it does not hold the lines: it may have any of them, and no line
/// is said to be added.
fn added_by(lines: &[&[u8]], path: &Path, parents: &[State]) -> Vec<bool> {
    let mut added = vec![true; lines.len()];
    for parent in parents {
        if parent.holds_no_file_of_its_own_at(path) {
            return vec![false; lines.len()];
        }
        let theirs = (parent.files.get(path))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let new = lost(lines, &self::lines(theirs));
        for (added, new) in added.iter_mut().zip(new) {
            *added &= new;
        }
    }
    added
}

/// What a file under the records directory is to the check.
#[derive(Clone, Copy)]
enum Kind {
    /// One approver's records: a file directly in the directory, named
    /// `<approver>.jsonl`.
    Records,
    /// A stored view: any file under the directory of the views.
    View,
    /// A stored version of the policy: any file under the directory of the
    /// versions.
    Version,
}

impl Kind {
    /// What a stored file of the kind is named as, when it is removed or
    /// changed.
    const fn stored(self) -> What {
        match self {
            Kind::Version => What::Version,
            Kind::Records | Kind::View => What::View,
        }
    }
}

/// [`kind_of`] with the stored versions of the policy (`versions`) or
/// without them: a file under their directory is then not one that is
/// looked at.
fn kind_in(records_dir: &Path, path: &Path, versions: bool) -> Option<Kind> {
    kind_of(records_dir, path).filter(|kind| versions || !matches!(kind, Kind::Version))
}

fn kind_of(records_dir: &Path, path: &Path) -> Option<Kind> {
    let below = path.strip_prefix(records_dir).ok()?;
    let mut names = below.components();
    let first = names.next()?;
    if names.next().is_none() {
        (below
            .extension()
            .is_some_and(|extension| extension == "jsonl"))
        .then_some(Kind::Records)
    } else if first.as_os_str() == POLICIES_DIR {
        Some(Kind::Version)
    } else {
        (first.as_os_str() == VIEWS_DIR).then_some(Kind::View)
    }
}

/// The lines of a record file, as they are read from it: a final line feed
/// ends the last line and does not start an empty one.
fn lines(content: &[u8]) -> Vec<&[u8]> {
    if content.is_empty() {
        return Vec::new();
    }
    content
        .strip_suffix(b"\n")
        .unwrap_or(content)
        .split(|&byte| byte == b'\n')
        .collect()
}

/// For each line of `before`, whether it is lost in `now`: outside a longest
/// run of lines the two have in common in the same order, so that as few
/// lines as can be are named.
///
/// The memory used is in proportion to the two files, however often a line
/// is repeated in them. When nothing is lost, which is almost every time,
/// one pass over the two finds it.
fn lost(before: &[&[u8]], now: &[&[u8]]) -> Vec<bool> {
    let mut later = now.iter();
    if before
        .iter()
        .all(|line| later.by_ref().any(|other| other == line))
    {
        return vec![false; before.len()];
    }
    let mut kept = vec![false; before.len()];
    keep(before, now, 0, &mut kept);
    kept.into_iter().map(|kept| !kept).collect()
}

/// Marks in `kept`, from the place `at`, the lines of `before` that are in a
/// longest common subsequence of `before` and `now`: the one the shortest
/// edit script of Myers leaves, found from the middle outwards so that no
/// table of the two files is kept.
fn keep(before: &[&[u8]], now: &[&[u8]], at: usize, kept: &mut [bool]) {
    let first = before
        .iter()
        .zip(now)
        .take_while(|(before, now)| before == now)
        .count();
    kept[at..at + first].fill(true);
    let (before, now, at) = (&before[first..], &now[first..], at + first);
    let last = before
        .iter()
        .rev()
        .zip(now.iter().rev())
        .take_while(|(before, now)| before == now)
        .count();
    let (before, now) = (&before[..before.len() - last], &now[..now.len() - last]);
    kept[at + before.len()..at + before.len() + last].fill(true);
    if before.is_empty() || now.is_empty() {
        return;
    }

    let (from, to) = middle_snake(before, now);
    // With both ends unequal there are two edits at least, one on each side
    // of the middle: both parts are smaller. Were they not, going on would
    // never end.
    let smaller = from <= to
        && to.0 <= before.len()
        && to.1 <= now.len()
        && from != (0, 0)
        && to != (before.len(), now.len());
    if !smaller {
        return;
    }
    kept[at + from.0..at + to.0].fill(true);
    keep(&before[..from.0], &now[..from.1], at, kept);
    keep(&before[to.0..], &now[to.1..], at + to.0, kept);
}

/// The run of equal lines in the middle of a shortest edit script from
/// `before` to `now`: where it starts and where it ends, each as a place in
/// `before` and a place in `now`. Neither is empty.
///
/// This is the middle snake of the difference algorithm of Myers (1986), in its
/// variation of linear space: a search from the start and one from the end, each a step
/// longer in turn, until they meet. It keeps two rows of places and nothing
/// else.
// The places are signed while the search runs, since a diagonal is a
// difference of two of them; every one is within the two lengths.
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::many_single_char_names
)]
fn middle_snake(before: &[&[u8]], now: &[&[u8]]) -> ((usize, usize), (usize, usize)) {
    let (n, m) = (before.len() as isize, now.len() as isize);
    let delta = n - m;
    let odd = delta % 2 != 0;
    let most = (n + m + 1) / 2;
    // A row holds, for each diagonal from `-most - 1` to `most + 1`, how far
    // along `before` the search has come on it.
    let at = |diagonal: isize| (diagonal + most + 1) as usize;
    let mut forward = vec![0_isize; (2 * most + 3) as usize];
    let mut backward = vec![0_isize; (2 * most + 3) as usize];
    let place = |x: isize, y: isize| (x as usize, y as usize);
    for edits in 0..=most {
        for diagonal in (-edits..=edits).step_by(2) {
            let down = diagonal == -edits
                || (diagonal != edits && forward[at(diagonal - 1)] < forward[at(diagonal + 1)]);
            let mut x = if down {
                forward[at(diagonal + 1)]
            } else {
                forward[at(diagonal - 1)] + 1
            };
            let mut y = x - diagonal;
            let from = (x, y);
            while x < n && y < m && before[x as usize] == now[y as usize] {
                x += 1;
                y += 1;
            }
            forward[at(diagonal)] = x;
            let other = delta - diagonal;
            if odd && (-(edits - 1)..=edits - 1).contains(&other) && x + backward[at(other)] >= n {
                return (place(from.0, from.1), place(x, y));
            }
        }
        for diagonal in (-edits..=edits).step_by(2) {
            let down = diagonal == -edits
                || (diagonal != edits && backward[at(diagonal - 1)] < backward[at(diagonal + 1)]);
            let mut x = if down {
                backward[at(diagonal + 1)]
            } else {
                backward[at(diagonal - 1)] + 1
            };
            let mut y = x - diagonal;
            let from = (x, y);
            while x < n && y < m && before[(n - 1 - x) as usize] == now[(m - 1 - y) as usize] {
                x += 1;
                y += 1;
            }
            backward[at(diagonal)] = x;
            let other = delta - diagonal;
            if !odd && (-edits..=edits).contains(&other) && x + forward[at(other)] >= n {
                return (place(n - x, m - y), place(n - from.0, m - from.1));
            }
        }
    }
    // The two searches meet within `most` edits; a place that is no smaller
    // part makes the caller stop.
    ((0, 0), (0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::{BTreeMap, BTreeSet};

    use crate::storage::{Committed, InMemory, Parent, Range, Step};

    const ALICE: &str = "project/records/alice.jsonl";
    const VIEW: &str = "project/records/views/ab.json";

    fn files(files: &[(&str, &str)]) -> BTreeMap<PathBuf, Vec<u8>> {
        files
            .iter()
            .map(|(path, content)| (PathBuf::from(path), content.as_bytes().to_vec()))
            .collect()
    }

    fn parent(id: &str, held: &[(&str, &str)]) -> Parent {
        Parent {
            id: id.to_owned(),
            full_id: String::new(),
            files: files(held),
            links: BTreeSet::new(),
            submodules: BTreeSet::new(),
        }
    }

    /// A project whose `HEAD` holds `head`, whose working tree holds `tree`,
    /// and whose history has `parents`.
    fn project(parents: Vec<Parent>, head: &[(&str, &str)], tree: &[(&str, &str)]) -> InMemory {
        let storage = InMemory::new();
        for (path, content) in tree {
            storage.put(*path, *content);
        }
        storage.set_history(Ok(Committed {
            id: "9999999".to_owned(),
            full_id: String::new(),
            head: files(head),
            links: BTreeSet::new(),
            submodules: BTreeSet::new(),
            parents,
        }));
        storage
    }

    fn checked(storage: &InMemory) -> Vec<String> {
        check(Path::new("project"), storage, &Issuers::default())
            .expect("the history is read")
            .iter()
            .map(|missing| missing.to_string().replace('\\', "/"))
            .collect()
    }

    fn lost_of(before: &[&str], now: &[&str]) -> Vec<usize> {
        let before: Vec<&[u8]> = before.iter().map(|line| line.as_bytes()).collect();
        let now: Vec<&[u8]> = now.iter().map(|line| line.as_bytes()).collect();
        lost(&before, &now)
            .into_iter()
            .enumerate()
            .filter_map(|(index, lost)| lost.then_some(index))
            .collect()
    }

    #[test]
    fn lines_appended_after_or_added_between_the_old_ones_lose_none() {
        assert_eq!(lost_of(&["a", "b"], &["a", "b"]), [] as [usize; 0]);
        assert_eq!(lost_of(&["a", "b"], &["a", "b", "c"]), [] as [usize; 0]);
        assert_eq!(
            lost_of(&["a", "b"], &["x", "a", "y", "b", "z"]),
            [] as [usize; 0]
        );
        assert_eq!(lost_of(&[], &["a"]), [] as [usize; 0]);
    }

    #[test]
    fn a_line_that_is_removed_or_rewritten_is_lost_and_the_others_are_not() {
        assert_eq!(lost_of(&["a", "b", "c"], &["a", "c"]), [1]);
        assert_eq!(lost_of(&["a", "b", "c"], &["a", "B", "c"]), [1]);
        assert_eq!(lost_of(&["a", "b", "c"], &["a", "b"]), [2]);
        assert_eq!(lost_of(&["a", "b", "c"], &[]), [0, 1, 2]);
    }

    #[test]
    fn a_line_that_moved_is_the_one_lost_and_not_the_lines_it_passed() {
        // `a` went from the first place to the last: the three it passed
        // are still in their order.
        assert_eq!(lost_of(&["a", "b", "c", "d"], &["b", "c", "d", "a"]), [0]);
        // Two lines swapped: one of them is out of order, whichever.
        assert_eq!(lost_of(&["a", "b"], &["b", "a"]).len(), 1);
    }

    #[test]
    fn a_line_that_was_there_twice_must_be_there_twice() {
        assert_eq!(lost_of(&["a", "a", "b"], &["a", "b"]).len(), 1);
        assert_eq!(
            lost_of(&["a", "a", "b"], &["a", "x", "a", "b"]),
            [] as [usize; 0]
        );
        assert_eq!(
            lost_of(&["a", "b", "a"], &["a", "a", "a", "b", "a"]),
            [] as [usize; 0]
        );
    }

    /// The length of a longest common subsequence, by the table: what the
    /// comparison is held against.
    fn longest(before: &[&str], now: &[&str]) -> usize {
        let mut row = vec![0_usize; now.len() + 1];
        for line in before {
            let mut diagonal = 0;
            for (index, other) in now.iter().enumerate() {
                let above = row[index + 1];
                row[index + 1] = if line == other {
                    diagonal + 1
                } else {
                    above.max(row[index])
                };
                diagonal = above;
            }
        }
        row[now.len()]
    }

    #[test]
    fn as_few_lines_as_can_be_are_lost_whatever_the_two_files_are() {
        // Arrange: files of a few different lines, so that lines repeat,
        // from a generator that gives the same files every time.
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % below).expect("a small number")
        };
        let names = ["a", "b", "c", "d"];
        for _ in 0..3000 {
            let kinds = 1 + next(4);
            let before: Vec<&str> = (0..next(9)).map(|_| names[next(kinds as u64)]).collect();
            let now: Vec<&str> = (0..next(9)).map(|_| names[next(kinds as u64)]).collect();

            // Act
            let lost = lost_of(&before, &now);

            // Assert: what is kept is as long as can be, and is in `now` in
            // its order.
            let kept: Vec<&str> = (0..before.len())
                .filter(|index| !lost.contains(index))
                .map(|index| before[index])
                .collect();
            assert_eq!(kept.len(), longest(&before, &now), "{before:?} {now:?}");
            let mut later = now.iter();
            assert!(
                kept.iter()
                    .all(|line| later.by_ref().any(|other| other == line)),
                "{before:?} {now:?} {kept:?}"
            );
        }
    }

    #[test]
    fn a_file_of_one_line_many_times_is_compared_in_memory_of_its_own_size() {
        // Arrange: a line 200,000 times. A pair for every two equal lines
        // would be 40,000,000,000 of them.
        const COPIES: usize = 200_000;
        let copy: &[u8] = b"the same record";
        let other: &[u8] = b"another record";
        let before = vec![copy; COPIES];

        // Act / Assert: a line added at the top loses nothing.
        let mut added = vec![other];
        added.extend(&before);
        assert!(!lost(&before, &added).contains(&true));

        // Act / Assert: one copy fewer loses one line.
        let fewer = &before[1..];
        assert_eq!(lost(&before, fewer).iter().filter(|lost| **lost).count(), 1);

        // Act / Assert: a line of the middle rewritten, and one added at
        // the top, loses that line alone.
        let mut before = before;
        before[COPIES / 2] = b"a record of the middle";
        let mut rewritten = vec![other];
        rewritten.extend(&before);
        rewritten[COPIES / 2 + 1] = other;
        let lost: Vec<usize> = lost(&before, &rewritten)
            .into_iter()
            .enumerate()
            .filter_map(|(index, lost)| lost.then_some(index))
            .collect();
        assert_eq!(lost, [COPIES / 2]);
    }

    #[test]
    fn a_copy_the_working_tree_lacks_is_not_said_of_one_line_in_particular() {
        // Arrange: the parent has a line twice and HEAD once. The working
        // tree has it once too, after another line, where the comparison
        // with it finds the other copy missing.
        let twice = project(
            vec![parent("1111111", &[(ALICE, "a\na\n")])],
            &[(ALICE, "a\n")],
            &[(ALICE, "a\n")],
        );
        twice.put(ALICE, "x\na\n");
        // The working tree has both copies again.
        let restored = project(
            vec![parent("1111111", &[(ALICE, "a\na\n")])],
            &[(ALICE, "a\n")],
            &[(ALICE, "a\na\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&twice),
            [
                "project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from HEAD, \
                 and the working tree lacks a copy of the same line"
            ]
        );
        assert_eq!(
            checked(&restored),
            ["project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from HEAD"]
        );
    }

    /// A reader that fails the test when a file the check does not cover is
    /// opened.
    struct OnlyRecords<'s>(&'s InMemory);

    impl ReadText for OnlyRecords<'_> {
        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            let name = path.to_string_lossy().replace('\\', "/");
            assert!([ALICE, VIEW].contains(&name.as_str()), "{name} was opened");
            self.0.read(path)
        }

        fn list(&self, dir: &Path) -> std::io::Result<Vec<crate::storage::Entry>> {
            self.0.list(dir)
        }

        fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
            self.0.committed(project, paths)
        }
    }

    #[test]
    fn a_file_the_check_does_not_cover_is_not_opened() {
        // Arrange: files of the history that are no records, beside one
        // that is.
        let held = [
            ("project/records/notes.txt", "notes\n"),
            ("project/records/drafts/alice.jsonl", "one\n"),
            (ALICE, "one\n"),
        ];
        let storage = project(vec![parent("1111111", &held)], &held, &[(ALICE, "one\n")]);

        // Act / Assert
        let missing = check(
            Path::new("project"),
            &OnlyRecords(&storage),
            &Issuers::default(),
        )
        .expect("it is read");
        assert_eq!(missing, []);
    }

    const CRLF: &str = "the working tree has CRLF line endings where HEAD has LF: git's \
                        line-ending conversion wrote the file so, and a record is compared byte for \
                        byte";

    #[test]
    fn a_file_that_differs_by_its_line_endings_alone_is_named_once() {
        // Arrange: the working tree has every line of HEAD with CR LF, a
        // line HEAD does not have yet with LF, and the view with CR LF.
        let storage = project(
            Vec::new(),
            &[(ALICE, "one\ntwo\n"), (VIEW, "{\n  \"a\": 1\n}\n")],
            &[
                (ALICE, "one\r\ntwo\r\nthree\n"),
                (VIEW, "{\r\n  \"a\": 1\r\n}\r\n"),
            ],
        );

        // Act / Assert: one finding for each file, and no line.
        assert_eq!(
            checked(&storage),
            [
                format!("project/records/alice.jsonl: {CRLF}"),
                format!("project/records/views/ab.json: {CRLF}"),
            ]
        );
    }

    #[test]
    fn a_carriage_return_at_the_end_of_a_file_without_a_line_feed_is_a_changed_line() {
        // Arrange: the last line ends with a carriage return and no line
        // feed, which no conversion of git writes.
        let bare = project(Vec::new(), &[(ALICE, "one\n")], &[(ALICE, "one\r")]);
        let last = project(
            Vec::new(),
            &[(ALICE, "one\ntwo\n")],
            &[(ALICE, "one\r\ntwo\r")],
        );
        let converted = project(Vec::new(), &[(ALICE, "one\n")], &[(ALICE, "one\r\n")]);

        // Act / Assert: the line is named, and the file's line endings only
        // where a line feed follows.
        assert_eq!(
            checked(&bare),
            [format!("project/records/alice.jsonl: line 1 {OF_HEAD}")]
        );
        assert_eq!(
            checked(&last),
            [
                format!("project/records/alice.jsonl: line 2 {OF_HEAD}"),
                format!("project/records/alice.jsonl: {CRLF}"),
            ]
        );
        assert_eq!(
            checked(&converted),
            [format!("project/records/alice.jsonl: {CRLF}")]
        );
    }

    /// A reader for which nothing is a regular file, and that fails the
    /// test when a file is opened.
    struct NoRegularFile<'s>(&'s InMemory);

    impl ReadText for NoRegularFile<'_> {
        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            panic!("{} was opened", path.display());
        }

        fn list(&self, dir: &Path) -> std::io::Result<Vec<crate::storage::Entry>> {
            self.0.list(dir)
        }

        fn is_file(&self, _: &Path) -> bool {
            false
        }

        fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
            self.0.committed(project, paths)
        }
    }

    #[test]
    fn what_is_no_regular_file_in_the_working_tree_is_not_opened_and_counts_as_gone() {
        // Arrange: a parent and HEAD with a record file and a view, and a
        // line HEAD lacks, so that every read of the working tree is asked
        // for.
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo\n"), (VIEW, "{}\n")])],
            &[(ALICE, "one\n")],
            &[(ALICE, "one\ntwo\n"), (VIEW, "{}\n")],
        );

        // Act
        let missing: Vec<String> = check(
            Path::new("project"),
            &NoRegularFile(&storage),
            &Issuers::default(),
        )
        .expect("the history is read")
        .iter()
        .map(|missing| missing.to_string().replace('\\', "/"))
        .collect();

        // Assert
        assert_eq!(
            missing,
            [
                format!("project/records/alice.jsonl: line 1 {OF_HEAD}"),
                "project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from HEAD \
                 and from the working tree"
                    .to_owned(),
                "project/records/views/ab.json: the stored view of parent commit 1111111 is \
                 removed or changed in HEAD and in the working tree"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn a_line_that_is_really_missing_is_listed_in_a_file_with_crlf_too() {
        // Arrange: of the three lines of HEAD the working tree has two, with
        // CR LF.
        let storage = project(
            Vec::new(),
            &[(ALICE, "one\ntwo\nthree\n")],
            &[(ALICE, "one\r\nthree\r\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                format!("project/records/alice.jsonl: line 2 {OF_HEAD}"),
                format!("project/records/alice.jsonl: {CRLF}"),
            ]
        );
    }

    #[test]
    fn a_carriage_return_that_is_not_a_line_ending_of_the_file_is_no_excuse() {
        // Arrange: a view with a carriage return that no line feed follows,
        // and a record file where dropping carriage returns brings nothing
        // back.
        let storage = project(
            Vec::new(),
            &[(ALICE, "one\ntwo\n"), (VIEW, "{}\n")],
            &[(ALICE, "one\nother\r\n"), (VIEW, "{}\r")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                format!("project/records/alice.jsonl: line 2 {OF_HEAD}"),
                "project/records/views/ab.json: the stored view of HEAD is removed or changed in \
                 the working tree"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn a_symbolic_link_a_commit_has_where_the_check_looks_is_named_with_the_commit() {
        // Arrange: HEAD has a record file and a view as links, a parent the
        // directory of the views, and both a link the check does not cover.
        let links =
            |paths: &[&str]| -> BTreeSet<PathBuf> { paths.iter().map(PathBuf::from).collect() };
        let storage = InMemory::new();
        storage.set_history(Ok(Committed {
            id: String::new(),
            full_id: String::new(),
            head: BTreeMap::new(),
            links: links(&[ALICE, VIEW, "project/records/notes.txt"]),
            submodules: BTreeSet::new(),
            parents: vec![Parent {
                id: "1111111".to_owned(),
                full_id: String::new(),
                files: BTreeMap::new(),
                links: links(&["project/records/views", "project/records/notes.txt"]),
                submodules: BTreeSet::new(),
            }],
        }));

        // Act / Assert
        let file = "a record file committed as a symbolic link cannot be checked against the \
                    history; commit the file itself";
        assert_eq!(
            checked(&storage),
            [
                format!("project/records/alice.jsonl: a symbolic link in HEAD: {file}"),
                "project/records/views: a symbolic link in parent commit 1111111: a directory of \
                 records committed as a symbolic link cannot be checked against the history; \
                 commit the directory itself"
                    .to_owned(),
                format!("project/records/views/ab.json: a symbolic link in HEAD: {file}"),
            ]
        );
    }

    const OF_HEAD: &str = "of HEAD is missing from the working tree";

    #[test]
    fn a_carriage_return_is_part_of_a_line() {
        // Arrange: the working tree has the lines with CR LF.
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo\n")])],
            &[(ALICE, "one\ntwo\n")],
            &[(ALICE, "one\r\ntwo\r\n")],
        );

        // Act / Assert: the check does not hold, though no line is named.
        assert_eq!(
            checked(&storage),
            [format!("project/records/alice.jsonl: {CRLF}")]
        );
    }

    #[test]
    fn a_last_line_without_a_line_feed_is_the_same_line() {
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo")])],
            &[(ALICE, "one\ntwo\nthree")],
            &[(ALICE, "one\ntwo\nthree\nfour\n")],
        );

        assert_eq!(checked(&storage), [] as [&str; 0]);
    }

    #[test]
    fn a_line_head_has_must_be_in_the_working_tree_whichever_commit_added_it() {
        // Arrange: `two` is of the commit at HEAD, and of no parent.
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\n")])],
            &[(ALICE, "one\ntwo\n")],
            &[(ALICE, "one\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [format!("project/records/alice.jsonl: line 2 {OF_HEAD}")]
        );
    }

    #[test]
    fn a_history_of_one_commit_is_checked_against_the_working_tree() {
        let storage = project(
            Vec::new(),
            &[(ALICE, "one\ntwo\n"), (VIEW, "{}\n")],
            &[(ALICE, "two\n")],
        );

        assert_eq!(
            checked(&storage),
            [
                format!("project/records/alice.jsonl: line 1 {OF_HEAD}"),
                "project/records/views/ab.json: the stored view of HEAD is removed or changed in \
                 the working tree"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn what_no_commit_holds_is_not_checked() {
        // Arrange: a history without a commit, and one whose commits do
        // not have the file.
        let unborn = project(Vec::new(), &[], &[(ALICE, "one\n")]);
        let untracked = project(vec![parent("1111111", &[])], &[], &[(ALICE, "one\n")]);

        // Act / Assert
        assert_eq!(checked(&unborn), [] as [&str; 0]);
        assert_eq!(checked(&untracked), [] as [&str; 0]);
    }

    #[test]
    fn a_line_is_named_with_the_commit_that_has_it_and_where_it_is_missing() {
        // Arrange: of the parent's lines, HEAD has the third only. The
        // working tree has the first again, and not the third.
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo\nthree\n")])],
            &[(ALICE, "three\n")],
            &[(ALICE, "one\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                "project/records/alice.jsonl: line 1 of parent commit 1111111 is missing from HEAD"
                    .to_owned(),
                format!("project/records/alice.jsonl: line 1 {OF_HEAD}"),
                "project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from HEAD \
                 and from the working tree"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn a_record_file_that_is_gone_has_every_line_missing() {
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo\n")])],
            &[],
            &[("project/records/alicia.jsonl", "one\ntwo\n")],
        );

        assert_eq!(
            checked(&storage),
            [
                "project/records/alice.jsonl: line 1 of parent commit 1111111 is missing from HEAD \
                 and from the working tree",
                "project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from HEAD \
                 and from the working tree",
            ]
        );
    }

    #[test]
    fn a_stored_view_that_is_removed_or_changed_is_named_by_its_path_and_the_commit() {
        // Arrange: one view changed in the working tree, one removed from
        // the commit and the working tree, one removed from the commit and
        // back in the working tree, one as it was.
        let storage = project(
            vec![parent(
                "1111111",
                &[
                    (VIEW, "{}\n"),
                    ("project/records/views/cd.json", "{}\n"),
                    ("project/records/views/ce.json", "{}\n"),
                    ("project/records/views/ef.json", "{}\n"),
                ],
            )],
            &[(VIEW, "{}\n"), ("project/records/views/ef.json", "{}\n")],
            &[
                (VIEW, "{ }\n"),
                ("project/records/views/ce.json", "{}\n"),
                ("project/records/views/ef.json", "{}\n"),
            ],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                "project/records/views/ab.json: the stored view of HEAD is removed or changed in \
                 the working tree",
                "project/records/views/cd.json: the stored view of parent commit 1111111 is \
                 removed or changed in HEAD and in the working tree",
                "project/records/views/ce.json: the stored view of parent commit 1111111 is \
                 removed or changed in HEAD",
            ]
        );
    }

    #[test]
    fn every_parent_of_a_merge_is_compared() {
        // Arrange: the merge kept the first parent's file and dropped the
        // line the second parent had added.
        let storage = project(
            vec![
                parent("1111111", &[(ALICE, "one\n")]),
                parent("2222222", &[(ALICE, "one\ntwo\n")]),
            ],
            &[(ALICE, "one\n")],
            &[(ALICE, "one\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                "project/records/alice.jsonl: line 2 of parent commit 2222222 is missing from HEAD \
              and from the working tree"
            ]
        );
    }

    #[test]
    fn a_merge_that_keeps_the_lines_of_both_parents_holds() {
        let storage = project(
            vec![
                parent("1111111", &[(ALICE, "one\ntwo\n")]),
                parent("2222222", &[(ALICE, "one\nthree\n")]),
            ],
            &[(ALICE, "one\ntwo\nthree\n")],
            &[(ALICE, "one\ntwo\nthree\n")],
        );

        assert_eq!(checked(&storage), [] as [&str; 0]);
    }

    #[test]
    fn the_missing_are_listed_by_file_then_line_then_commit_with_head_last() {
        let storage = project(
            vec![
                parent(
                    "1111111",
                    &[("project/records/bob.jsonl", "b1\n"), (ALICE, "a1\na2\n")],
                ),
                parent("2222222", &[(ALICE, "a1\n"), (VIEW, "{}\n")]),
            ],
            &[("project/records/bob.jsonl", "b0\n")],
            &[],
        );

        let listed: Vec<String> = checked(&storage)
            .iter()
            .map(|line| {
                let (path, rest) = line.split_once(": ").expect("a path and a sentence");
                let words: Vec<&str> = rest.split(' ').collect();
                let commit = match words.iter().position(|word| *word == "commit") {
                    Some(place) => words[place + 1],
                    None => "HEAD",
                };
                let what = if words[0] == "line" { words[1] } else { "view" };
                format!("{path} {what} {commit}")
            })
            .collect();
        assert_eq!(
            listed,
            [
                "project/records/alice.jsonl 1 1111111",
                "project/records/alice.jsonl 1 2222222",
                "project/records/alice.jsonl 2 1111111",
                "project/records/bob.jsonl 1 1111111",
                "project/records/bob.jsonl 1 HEAD",
                "project/records/views/ab.json view 2222222",
            ]
        );
    }

    #[test]
    fn what_is_not_a_record_file_or_a_stored_view_is_not_checked() {
        let other = [
            ("project/records/README.md", "notes\n"),
            ("project/records/drafts/alice.jsonl", "one\n"),
            ("project/elsewhere/alice.jsonl", "one\n"),
        ];
        let storage = project(vec![parent("1111111", &other)], &other, &[]);

        assert_eq!(checked(&storage), [] as [&str; 0]);
    }

    #[test]
    fn a_history_that_cannot_be_read_is_an_error_with_its_reason() {
        // Arrange
        let storage = InMemory::new();

        // Act / Assert: no history was given, then one that cannot be read.
        assert_eq!(
            check(Path::new("project"), &storage, &Issuers::default()),
            Err(Unread::NotKept)
        );
        storage.set_history(Err(Unread::Parent));
        assert_eq!(
            check(Path::new("project"), &storage, &Issuers::default()),
            Err(Unread::Parent)
        );
    }

    fn step(id: &str, parents: Vec<Parent>, held: &[(&str, &str)]) -> Step {
        Step {
            id: id.to_owned(),
            committed: Committed {
                id: id.to_owned(),
                full_id: String::new(),
                head: files(held),
                links: BTreeSet::new(),
                submodules: BTreeSet::new(),
                parents,
            },
        }
    }

    fn checked_since(steps: Vec<Step>) -> Vec<String> {
        let storage = InMemory::new();
        storage.set_range(Ok(Range {
            since: "0000000".to_owned(),
            head: "9999999".to_owned(),
            steps,
        }));
        // What `HEAD` holds is read for its manifest alone.
        storage.set_history(Ok(Committed {
            id: "9999999".to_owned(),
            ..Committed::default()
        }));
        let checked = check_since(Path::new("project"), &storage, &Issuers::default(), "base")
            .expect("the range is read");
        assert_eq!(checked.since, "0000000");
        assert_eq!(checked.head, "9999999");
        checked
            .removed
            .iter()
            .map(|removed| removed.to_string().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn a_range_whose_commits_only_append_holds() {
        let steps = vec![
            step(
                "aaaaaaa",
                vec![parent("0000000", &[(ALICE, "one\n")])],
                &[(ALICE, "one\ntwo\n")],
            ),
            step(
                "bbbbbbb",
                vec![parent("aaaaaaa", &[(ALICE, "one\ntwo\n"), (VIEW, "{}\n")])],
                &[(ALICE, "one\ntwo\nthree\n"), (VIEW, "{}\n")],
            ),
        ];

        assert_eq!(checked_since(steps), [] as [&str; 0]);
    }

    #[test]
    fn a_commit_in_the_middle_of_a_range_that_removes_a_line_is_named() {
        // Arrange: the second commit removes a line and a view; the third
        // puts neither back, and is not at fault.
        let steps = vec![
            step(
                "aaaaaaa",
                vec![parent("0000000", &[(ALICE, "one\n")])],
                &[(ALICE, "one\ntwo\n")],
            ),
            step(
                "bbbbbbb",
                vec![parent("aaaaaaa", &[(ALICE, "one\ntwo\n"), (VIEW, "{}\n")])],
                &[(ALICE, "two\n")],
            ),
            step(
                "ccccccc",
                vec![parent("bbbbbbb", &[(ALICE, "two\n")])],
                &[(ALICE, "two\nthree\n")],
            ),
        ];

        // Act / Assert
        assert_eq!(
            checked_since(steps),
            [
                "project/records/alice.jsonl: line 1 of parent commit aaaaaaa is missing from \
                 commit bbbbbbb",
                "project/records/views/ab.json: the stored view of parent commit aaaaaaa is removed \
                 or changed in commit bbbbbbb",
            ]
        );
    }

    #[test]
    fn every_commit_with_something_removed_is_reported_oldest_first_with_every_parent() {
        // Arrange: a commit that removes a line, and a later merge that
        // drops what its second parent added.
        let steps = vec![
            step(
                "bbbbbbb",
                vec![parent("aaaaaaa", &[(ALICE, "one\ntwo\n")])],
                &[(ALICE, "one\n")],
            ),
            step(
                "ddddddd",
                vec![
                    parent("bbbbbbb", &[(ALICE, "one\n")]),
                    parent("ccccccc", &[(ALICE, "one\nthree\n")]),
                ],
                &[(ALICE, "one\n")],
            ),
        ];

        // Act / Assert
        assert_eq!(
            checked_since(steps),
            [
                "project/records/alice.jsonl: line 2 of parent commit aaaaaaa is missing from \
                 commit bbbbbbb",
                "project/records/alice.jsonl: line 2 of parent commit ccccccc is missing from \
                 commit ddddddd",
            ]
        );
    }

    #[test]
    fn a_commit_of_a_range_that_has_a_symbolic_link_where_the_check_looks_is_named() {
        // Arrange: the first commit has a record file as a link, and the
        // second has the file itself.
        let mut linking = step("aaaaaaa", vec![parent("0000000", &[])], &[]);
        linking.committed.links = [PathBuf::from(ALICE), PathBuf::from("project/records/notes")]
            .into_iter()
            .collect();
        let mut parent_with_the_link = parent("aaaaaaa", &[]);
        parent_with_the_link.links = [PathBuf::from(ALICE)].into_iter().collect();
        let steps = vec![
            linking,
            step("bbbbbbb", vec![parent_with_the_link], &[(ALICE, "one\n")]),
        ];

        // Act / Assert: once, for the commit that has it.
        assert_eq!(
            checked_since(steps),
            [
                "project/records/alice.jsonl: a symbolic link in commit aaaaaaa: a record file \
              committed as a symbolic link cannot be checked against the history; commit the file \
              itself"
            ]
        );
    }

    #[test]
    fn a_range_that_cannot_be_read_is_an_error_with_its_reason() {
        // Arrange
        let storage = InMemory::new();
        let check = || check_since(Path::new("project"), &storage, &Issuers::default(), "base");

        // Act / Assert
        assert_eq!(check(), Err(RangeError::Unread(Unread::NotKept)));
        storage.set_range(Err(RangeError::NotAnAncestor));
        assert_eq!(check(), Err(RangeError::NotAnAncestor));
        storage.set_range(Err(RangeError::Commit("aaaaaaa".to_owned())));
        assert_eq!(
            check().expect_err("the range is not read").to_string(),
            "commit aaaaaaa or a parent of it cannot be read"
        );
    }

    /// A manifest that names a policy file.
    const WITH_A_POLICY: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
                                 [policy]\nfile = \"project.inkapolicy\"\n";

    /// The commit the range of a [`Moving`] starts after, by its full id.
    const SINCE: &str = "000000000000";

    /// A history that may name other commits at each reading: `heads` and
    /// `parents` are the commit `HEAD` names and its parent at each
    /// reading of `HEAD`, and `ends` the commit a range ends with at each
    /// reading of the range, each by its full id. The last of each is
    /// given from then on.
    ///
    /// `shown` is how many characters of a full id the short id has at
    /// each reading, of `HEAD` or of the range, in the order they are
    /// made: the whole of it when none is given.
    struct Moving {
        heads: &'static [&'static str],
        parents: &'static [&'static str],
        ends: &'static [&'static str],
        shown: &'static [usize],
        of_head: std::cell::Cell<usize>,
        of_range: std::cell::Cell<usize>,
    }

    impl Moving {
        fn new(
            heads: &'static [&'static str],
            parents: &'static [&'static str],
            ends: &'static [&'static str],
        ) -> Self {
            Self {
                heads,
                parents,
                ends,
                shown: &[usize::MAX],
                of_head: std::cell::Cell::new(0),
                of_range: std::cell::Cell::new(0),
            }
        }

        /// The same history, with short ids of `shown` characters at each
        /// reading.
        fn shown(self, shown: &'static [usize]) -> Self {
            Self { shown, ..self }
        }

        fn at(given: &[&'static str], reading: usize) -> &'static str {
            given[reading.min(given.len() - 1)]
        }

        /// The short id of the commit `full` at the reading that is being
        /// made.
        fn short(&self, full: &str) -> String {
            let reading = self.of_head.get() + self.of_range.get();
            let shown = self.shown[reading.min(self.shown.len() - 1)];
            full[..shown.min(full.len())].to_owned()
        }
    }

    impl ReadText for Moving {
        fn read(&self, _: &Path) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }

        fn list(&self, _: &Path) -> std::io::Result<Vec<crate::storage::Entry>> {
            Ok(Vec::new())
        }

        fn committed(&self, _: &Path, _: &[&Path]) -> Result<Committed, Unread> {
            let reading = self.of_head.get();
            let commit = Self::at(self.heads, reading);
            let earlier = Self::at(self.parents, reading);
            let held = [("project/inka.toml", WITH_A_POLICY)];
            let committed = Committed {
                id: self.short(commit),
                full_id: commit.to_owned(),
                head: files(&held),
                links: BTreeSet::new(),
                submodules: BTreeSet::new(),
                parents: vec![Parent {
                    full_id: earlier.to_owned(),
                    ..parent(&self.short(earlier), &held)
                }],
            };
            self.of_head.set(self.of_head.get() + 1);
            Ok(committed)
        }

        fn committed_since(
            &self,
            _: &Path,
            _: &[&Path],
            _: &str,
            _: &mut dyn FnMut(Step),
        ) -> Result<crate::storage::Ends, RangeError> {
            let head = Self::at(self.ends, self.of_range.get());
            let ends = crate::storage::Ends {
                since: self.short(SINCE),
                since_commit: SINCE.to_owned(),
                head: self.short(head),
                head_commit: head.to_owned(),
            };
            self.of_range.set(self.of_range.get() + 1);
            Ok(ends)
        }
    }

    #[test]
    fn a_record_on_a_part_that_a_state_holds_twice_is_read_once() {
        // Arrange: a state whose record file has the same record on a part
        // on two lines.
        let record = PartRecord::new(crate::record::part::PartFields {
            part: crate::record::part::Part::Role("lead".to_owned()),
            view_hash: canonical::version_hash("a part"),
            label: crate::record::node::Label::Accept,
            comment: None,
            re: None,
            reviewer: "alice".to_owned(),
            timestamp: "2026-12-07T23:00:00Z".parse().expect("a timestamp"),
            phase: Some("draft".to_owned()),
            until: None,
            policy_hash: None,
            frontend: crate::record::node::Frontend::Review,
            signature: None,
        })
        .expect("a valid record");
        let line = serde_json::to_string(&record).expect("a record line");
        let held = files(&[(ALICE, &format!("{line}\n{line}\n"))]);
        let state = State {
            files: &held,
            links: &BTreeSet::new(),
            submodules: &BTreeSet::new(),
        };

        // Act
        let read = read_store(Path::new("project"), state, &Issuers::default());

        // Assert: both lines read, and the record counts once.
        let Ok(Records { parts, .. }) = read else {
            panic!("the store of the state reads");
        };
        assert_eq!(parts, [record]);
    }

    /// A history of which some paths cannot be read: a reading that asks
    /// for one of `unreadable`, paths inside the project, fails — of `HEAD`
    /// with `Unread::Parent`, of a range with the commit that cannot be
    /// read — as a reading does when a blob it asks for is not in the
    /// repository. Every other reading gives what `history` holds at the
    /// paths it asks for, as the one commit of the range too. The paths of
    /// each reading are noted in `asked`. The working tree holds `tree`.
    struct PartlyRead {
        history: Committed,
        tree: BTreeMap<PathBuf, Vec<u8>>,
        unreadable: &'static [&'static str],
        asked: std::cell::RefCell<Vec<Vec<PathBuf>>>,
    }

    impl PartlyRead {
        /// What the history holds at `paths`, or `None` when one of them
        /// cannot be read.
        fn reading(&self, project: &Path, paths: &[&Path]) -> Option<Committed> {
            (self.asked.borrow_mut()).push(paths.iter().map(|path| (*path).to_owned()).collect());
            if (paths.iter()).any(|path| self.unreadable.iter().any(|not| Path::new(not) == *path))
            {
                return None;
            }
            let asked = |path: &PathBuf| paths.iter().any(|at| path.starts_with(project.join(at)));
            let files = |files: &BTreeMap<PathBuf, Vec<u8>>| {
                (files.iter())
                    .filter(|(path, _)| asked(path))
                    .map(|(path, content)| (path.clone(), content.clone()))
                    .collect()
            };
            Some(Committed {
                id: self.history.id.clone(),
                full_id: self.history.id.clone(),
                head: files(&self.history.head),
                links: BTreeSet::new(),
                submodules: BTreeSet::new(),
                parents: (self.history.parents.iter())
                    .map(|parent| Parent {
                        id: parent.id.clone(),
                        full_id: parent.id.clone(),
                        files: files(&parent.files),
                        links: BTreeSet::new(),
                        submodules: BTreeSet::new(),
                    })
                    .collect(),
            })
        }

        fn asked(&self) -> Vec<Vec<String>> {
            (self.asked.borrow().iter())
                .map(|paths| {
                    (paths.iter())
                        .map(|path| path.display().to_string())
                        .collect()
                })
                .collect()
        }
    }

    impl ReadText for PartlyRead {
        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            (self.tree.get(path).cloned()).ok_or_else(|| std::io::ErrorKind::NotFound.into())
        }

        fn list(&self, _: &Path) -> std::io::Result<Vec<crate::storage::Entry>> {
            Ok(Vec::new())
        }

        fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
            self.reading(project, paths).ok_or(Unread::Parent)
        }

        fn committed_since(
            &self,
            project: &Path,
            paths: &[&Path],
            _: &str,
            each: &mut dyn FnMut(Step),
        ) -> Result<crate::storage::Ends, RangeError> {
            let id = self.history.id.clone();
            let committed =
                (self.reading(project, paths)).ok_or_else(|| RangeError::Commit(id.clone()))?;
            each(Step {
                id: id.clone(),
                committed,
            });
            Ok(crate::storage::Ends {
                since: "0000000".to_owned(),
                since_commit: "0000000".to_owned(),
                head_commit: id.clone(),
                head: id,
            })
        }
    }

    /// A `HEAD` that dropped the first record line of its parent, in a
    /// project whose manifests name a policy file, of whose history
    /// `unreadable` cannot be read.
    fn dropped_a_line(unreadable: &'static [&'static str]) -> PartlyRead {
        let before = [("project/inka.toml", WITH_A_POLICY), (ALICE, "one\ntwo\n")];
        let after = [("project/inka.toml", WITH_A_POLICY), (ALICE, "two\n")];
        PartlyRead {
            history: Committed {
                id: "aaaaaaa".to_owned(),
                full_id: String::new(),
                head: files(&after),
                links: BTreeSet::new(),
                submodules: BTreeSet::new(),
                parents: vec![parent("1111111", &before)],
            },
            tree: files(&after),
            unreadable,
            asked: std::cell::RefCell::default(),
        }
    }

    /// What [`check`] says of `storage`, with whether each thing said is
    /// that something was not checked.
    fn said_of(storage: &PartlyRead) -> Vec<(String, bool)> {
        check(Path::new("project"), storage, &Issuers::default())
            .expect("the records directory is read")
            .iter()
            .map(|found| (found.to_string(), found.what.is_not_checked()))
            .collect()
    }

    const LINE_DROPPED: &str = "project/records/alice.jsonl: line 1 of parent commit 1111111 is \
                                missing from HEAD and from the working tree";
    /// The line that says the versions were not checked. The path of the
    /// manifest is put together from its parts, so it has the separator of
    /// the platform.
    fn versions_not_checked() -> String {
        format!(
            "{}: the manifests of HEAD and of its parents, or the policy files they name, could \
             not be read from the history (a parent commit of HEAD cannot be read), so the \
             versions of the policy of HEAD were not checked against the history",
            Path::new("project").join("inka.toml").display()
        )
    }

    #[test]
    fn a_manifest_the_history_cannot_give_leaves_the_record_lines_checked_and_the_versions_not() {
        // Arrange: the blob of a manifest is not in the repository, so no
        // reading that asks for the manifests is made. `HEAD` lacks a line
        // of its parent.
        let storage = dropped_a_line(&["inka.toml"]);

        // Act
        let said = said_of(&storage);

        // Assert: the record lines were read apart, before the manifests
        // were asked for, and the line is reported as it is when
        // everything reads; the versions alone are said not to be checked.
        assert_eq!(
            said,
            [
                (versions_not_checked(), true),
                (LINE_DROPPED.to_owned(), false),
            ]
        );
        assert_eq!(storage.asked(), [["records"], ["inka.toml"]]);
    }

    #[test]
    fn a_policy_file_the_history_cannot_give_leaves_the_record_lines_checked_and_the_versions_not()
    {
        // Arrange: the manifests read and name a policy file, whose blob is
        // not in the repository. `HEAD` lacks a line of its parent.
        let storage = dropped_a_line(&["project.inkapolicy"]);

        // Act
        let said = said_of(&storage);

        // Assert: as when the manifests are not read.
        assert_eq!(
            said,
            [
                (versions_not_checked(), true),
                (LINE_DROPPED.to_owned(), false),
            ]
        );
        assert_eq!(
            storage.asked(),
            [["records"], ["inka.toml"], ["project.inkapolicy"]]
        );
    }

    #[test]
    fn the_record_lines_are_read_alone_and_compared_whatever_else_of_the_history_reads() {
        // Arrange: nothing but the records directory can be read.
        let storage = dropped_a_line(&["inka.toml", "project.inkapolicy"]);

        // Act
        let of_records = check_records(Path::new("project"), &storage)
            .expect("the records directory is read")
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();

        // Assert: one reading, of the records directory, and nothing said
        // of the versions.
        assert_eq!(of_records, [LINE_DROPPED]);
        assert_eq!(storage.asked(), [["records"]]);
    }

    #[test]
    fn a_range_whose_files_cannot_be_read_is_an_error_and_is_not_passed_over() {
        // Arrange: a range of one commit, whose manifest names a policy
        // file: the range is read for its manifests, `HEAD` for its own,
        // and the range cannot be read for its files, the policy file
        // among them.
        let storage = dropped_a_line(&["project.inkapolicy"]);

        // Act
        let checked = check_since(Path::new("project"), &storage, &Issuers::default(), "base");

        // Assert: `inka eval --since` fails on it, and the reading that
        // failed is the one that asked for the policy file the manifests
        // of the range name.
        assert_eq!(checked, Err(RangeError::Commit("aaaaaaa".to_owned())));
        assert_eq!(
            storage.asked(),
            [
                vec!["inka.toml"],
                vec!["inka.toml"],
                vec!["records", "inka.toml", "project.inkapolicy"],
            ]
        );
    }

    #[test]
    fn a_range_whose_manifests_cannot_be_read_is_an_error_and_is_not_passed_over() {
        // Arrange: the first reading of the range fails.
        let storage = dropped_a_line(&["inka.toml"]);

        // Act
        let checked = check_since(Path::new("project"), &storage, &Issuers::default(), "base");

        // Assert
        assert_eq!(checked, Err(RangeError::Commit("aaaaaaa".to_owned())));
        assert_eq!(storage.asked(), [["inka.toml"]]);
    }

    #[test]
    fn a_head_that_names_other_parents_at_the_second_reading_is_not_checked() {
        // Arrange: the manifests name a policy file, so the history is read
        // a second time for it, and `HEAD` has another parent by then.
        let moving = Moving::new(&["aaaaaaa"], &["1111111", "2222222"], &["aaaaaaa"]);

        // Act
        let checked = check(Path::new("project"), &moving, &Issuers::default());

        // Assert: the two readings are not put together.
        assert_eq!(checked, Err(Unread::Moved));
        assert_eq!(
            Unread::Moved.to_string(),
            "the history moved while it was read"
        );
    }

    #[test]
    fn a_head_that_names_a_sibling_with_the_same_parents_at_the_second_reading_is_not_checked() {
        // Arrange: `HEAD` is another commit the second time, as after an
        // amended commit, with the parent it had.
        let moving = Moving::new(&["aaaaaaa", "bbbbbbb"], &["1111111"], &["aaaaaaa"]);

        // Act
        let checked = check(Path::new("project"), &moving, &Issuers::default());

        // Assert
        assert_eq!(checked, Err(Unread::Moved));
    }

    #[test]
    fn a_history_that_stays_where_it_is_between_the_readings_is_checked() {
        // Arrange: the same commits at every reading.
        let still = || Moving::new(&["aaaaaaa"], &["1111111"], &["aaaaaaa"]);

        // Act
        let of_head = check(Path::new("project"), &still(), &Issuers::default());
        let of_range = check_since(Path::new("project"), &still(), &Issuers::default(), "base");

        // Assert: neither is taken for a history that moved.
        assert!(of_head.is_ok(), "{of_head:?}");
        assert!(of_range.is_ok(), "{of_range:?}");
    }

    #[test]
    fn a_range_whose_end_moved_between_its_two_readings_is_not_checked() {
        // Arrange: the range ends with another commit when it is read for
        // the files than when it was read for the manifests.
        let moving = Moving::new(&["aaaaaaa"], &["1111111"], &["aaaaaaa", "bbbbbbb"]);

        // Act
        let checked = check_since(Path::new("project"), &moving, &Issuers::default(), "base");

        // Assert
        assert_eq!(checked, Err(RangeError::Unread(Unread::Moved)));
    }

    #[test]
    fn a_head_that_moved_away_and_back_between_the_readings_of_a_range_is_not_checked() {
        // Arrange: the range ends with the same commit both times it is
        // read, and `HEAD` names another when its manifest is read between
        // the two.
        let moving = Moving::new(&["ccccccc"], &["1111111"], &["aaaaaaa"]);

        // Act
        let checked = check_since(Path::new("project"), &moving, &Issuers::default(), "base");

        // Assert
        assert_eq!(checked, Err(RangeError::Unread(Unread::Moved)));
    }

    #[test]
    fn a_head_whose_short_id_alone_is_another_at_a_later_reading_has_not_moved() {
        // Arrange: the same commits at every reading, named by short ids
        // of 7 characters at the first and of 12 afterwards, as when
        // `core.abbrev` is changed between two readings.
        let still =
            Moving::new(&["aaaaaaaaaaaa"], &["111111111111"], &["aaaaaaaaaaaa"]).shown(&[7, 12]);

        // Act
        let checked = check(Path::new("project"), &still, &Issuers::default());

        // Assert: the readings are of one commit, and are put together.
        assert!(checked.is_ok(), "{checked:?}");
        assert!(still.of_head.get() > 1);
    }

    #[test]
    fn a_head_that_is_another_commit_with_the_same_short_id_has_moved() {
        // Arrange: two commits whose ids start alike, shown by as many
        // characters as they share.
        let moving = Moving::new(
            &["aaaaaaaaaaaa", "aaaaaaabbbbb"],
            &["111111111111"],
            &["aaaaaaaaaaaa"],
        )
        .shown(&[7]);

        // Act
        let checked = check(Path::new("project"), &moving, &Issuers::default());

        // Assert
        assert_eq!(checked, Err(Unread::Moved));
    }

    #[test]
    fn a_range_whose_short_ids_alone_are_others_at_a_later_reading_has_not_moved() {
        // Arrange: the same range at every reading. The readings are of
        // the manifests of the range, of the manifest of `HEAD`, and of
        // the files of the range; the short ids grow before the second,
        // or before the third.
        let still = |shown| {
            Moving::new(&["aaaaaaaaaaaa"], &["111111111111"], &["aaaaaaaaaaaa"]).shown(shown)
        };

        for shown in [&[7, 12, 12], &[7, 7, 12]] {
            // Act
            let checked = check_since(
                Path::new("project"),
                &still(shown),
                &Issuers::default(),
                "base",
            );

            // Assert: the range is checked, and named as its last reading
            // names it.
            let checked = checked.unwrap_or_else(|error| panic!("{shown:?}: {error}"));
            assert_eq!(checked.since, SINCE);
            assert_eq!(checked.since_commit, SINCE);
            assert_eq!(checked.head, "aaaaaaaaaaaa");
        }
    }

    #[test]
    fn a_range_whose_end_is_another_commit_with_the_same_short_id_has_moved() {
        // Arrange: the range ends with another commit at its second
        // reading, or `HEAD` names another between the two, whose id
        // starts as that of the first as far as it is shown.
        let end = Moving::new(
            &["aaaaaaaaaaaa"],
            &["111111111111"],
            &["aaaaaaaaaaaa", "aaaaaaabbbbb"],
        )
        .shown(&[7]);
        let head = Moving::new(&["aaaaaaabbbbb"], &["111111111111"], &["aaaaaaaaaaaa"]).shown(&[7]);

        for moving in [end, head] {
            // Act
            let checked = check_since(Path::new("project"), &moving, &Issuers::default(), "base");

            // Assert
            assert_eq!(checked, Err(RangeError::Unread(Unread::Moved)));
        }
    }
}

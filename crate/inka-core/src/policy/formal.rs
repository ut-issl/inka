//! Which versions of the policy are formal, and what the version in the
//! file still lacks (`docs/en/design/policy-language.md` → Reviewing the
//! policy).
//!
//! A version becomes *formal* when each of its parts either is in the
//! version it replaces with the same hash, or has acceptances that name the
//! replaced version and meet that version's `accept policy` rules, with
//! that version's roles. The first version, and a restart, replace none:
//! their acceptances name no version, and `any(1)` is asked of each part.
//!
//! Everything is read from the policy in the file, the versions stored
//! beside the records, and the records on parts. No version is compared
//! with another in order or by time: the versions form a tree, by which
//! version the acceptances of each name, and a version is formal when
//! *some* formal version, or none, is one it replaces in this way. Whether
//! a record that names a version was written when it should have been is
//! not asked here: that is the check against the history.
//!
//! The formal versions are found as a least fixed point, starting from
//! none: a version is added when it replaces no version or one found
//! already, until no version is added. Versions whose acceptances name each
//! other in a circle are therefore never formal, and the order in which
//! the versions are read changes nothing.
//!
//! The roles of a reviewer are read from the formal versions
//! ([`Formality::roles`]): "rules from now, roles from then".

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::eval::PhaseOrder;
use crate::hash::ViewHash;
use crate::judge::Judge;
use crate::record::v2::{Label, same_name};
use crate::record::v3::PartRecord;
use crate::records::Records;
use crate::source::SourceMap;

use super::ast::Policy;
use super::canonical::{self, Canonical};
use super::count::{PartRules, Roles};
use super::select::PolicyPart;

/// What the records say of the versions of the policy: which are formal,
/// and how the version in the file stands.
#[derive(Debug, Clone, Default)]
pub struct Formality {
    roles: Arc<Roles>,
    /// What the version in the file lacks; `None` when it is formal, and
    /// in a project without a policy.
    not_formal: Option<NotFormal>,
    /// The version the version in the file replaces.
    replaces: Option<Replaces>,
}

/// The version a record on a part of the policy in the file names as the
/// one that is replaced (`spec.md` → Records (v3), `policy_hash`), as the
/// records say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replaces {
    /// No version: no version is formal, so the policy in the file is a
    /// first version.
    None,
    /// The one version it replaces.
    Version(ViewHash),
    /// More than one version could be the one: the records do not say
    /// which. `None` among them is no version.
    Open(Vec<Option<ViewHash>>),
}

/// The version of the policy in the file is not formal: what it lacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct NotFormal {
    /// The hash of the version in the file.
    pub version: String,
    /// Each version it could replace, with the parts whose acceptances are
    /// missing to replace that one.
    pub replacing: Vec<Replacing>,
    /// The holds in force on its parts, in record order.
    pub holds: Vec<PartHold>,
}

/// What a version lacks to replace another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Replacing {
    /// The hash of the version that would be replaced; `null` for none, as
    /// a first version and a restart replace none.
    pub replaces: Option<String>,
    /// The parts whose acceptances are missing, in the canonical order of
    /// the parts.
    pub missing: Vec<MissingPart>,
}

/// A part of the policy whose acceptances are missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MissingPart {
    /// The part, as a record names it: `role:<name>`, `phases`, `current`,
    /// `list` or `rule:<heading>`.
    pub part: String,
    /// The headings of the `accept policy` rules of the replaced version
    /// its acceptances do not meet. Empty when no rule is on the part and
    /// no acceptance counts for it: one from anyone is missing.
    pub rules: Vec<String>,
}

/// A hold in force on a part of the policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PartHold {
    /// The identifier of the hold record.
    pub id: String,
    /// The part it is on, as its record names it.
    pub part: String,
    pub by: Judge,
    pub comment: String,
}

impl Formality {
    /// What `records` say of the versions of `policy`, the policy in the
    /// file; with no policy, nothing.
    #[must_use]
    pub fn of(policy: Option<&Policy>, records: &Records) -> Self {
        Self::decide(policy.map(Version::of), records)
    }

    /// [`Formality::of`] for the policy in the file given in its canonical
    /// form.
    #[must_use]
    pub fn of_canonical(policy: &Canonical, records: &Records) -> Self {
        Self::decide(Version::read(policy.version, &policy.text), records)
    }

    fn decide(file: Option<Version>, records: &Records) -> Self {
        let Some(file) = file else {
            return Self::default();
        };
        let parts = records.on_parts();
        // The version in the file first, then the stored ones.
        let mut versions = vec![file];
        for (hash, text) in records.versions() {
            if versions.iter().all(|version| version.hash != *hash)
                && let Some(version) = Version::read(*hash, text)
            {
                versions.push(version);
            }
        }
        let holds = holds_on(&versions[0], parts);

        // The least fixed point: a version is formal when it replaces none,
        // or one found formal already.
        let mut formal = vec![false; versions.len()];
        let mut roles = Roles::default();
        loop {
            let mut added = false;
            for index in 0..versions.len() {
                // PROVISIONAL (#584, open question): a hold in force keeps
                // the version in the file from being formal, and the stored
                // versions are judged without the holds. The design keeps a
                // version that "is formal already" formal under a hold,
                // which cannot be told without comparing versions in time.
                if formal[index] || (index == 0 && !holds.is_empty()) {
                    continue;
                }
                let version = &versions[index];
                let replaces_one = replaced_by(version, &versions, parts)
                    .into_iter()
                    .filter(|replaced| replaced.is_none_or(|replaced| formal[replaced]))
                    .any(|replaced| {
                        let replaced = replaced.map(|replaced| &versions[replaced]);
                        missing(version, replaced, parts, &roles).is_empty()
                    });
                if replaces_one {
                    formal[index] = true;
                    roles.add(version.name.clone(), &version.policy);
                    added = true;
                }
            }
            if !added {
                break;
            }
        }

        let tree = Tree {
            versions: &versions,
            formal: &formal,
            parts,
            roles: &roles,
        };
        let replaces = tree.replaces();
        let not_formal = (!formal[0]).then(|| NotFormal {
            version: versions[0].name.clone(),
            replacing: tree.replacing(),
            holds,
        });
        Self {
            roles: Arc::new(roles),
            not_formal,
            replaces: Some(replaces),
        }
    }

    /// The roles of every formal version: what the roles of the reviewer of
    /// a record are read from.
    pub(crate) fn roles(&self) -> Arc<Roles> {
        Arc::clone(&self.roles)
    }

    /// What the version of the policy in the file lacks to be formal;
    /// `None` when it is formal, and in a project without a policy.
    #[must_use]
    pub fn not_formal(&self) -> Option<&NotFormal> {
        self.not_formal.as_ref()
    }

    /// The version the policy in the file replaces, as the records say it;
    /// `None` in a project without a policy.
    #[must_use]
    pub fn replaces(&self) -> Option<&Replaces> {
        self.replaces.as_ref()
    }
}

/// One version of the policy, as it is read to decide what is formal.
#[derive(Debug)]
struct Version {
    hash: ViewHash,
    /// The hash as a record spells it.
    name: String,
    /// The policy with its declarations in canonical order: the order of
    /// the parts of `canonical`, which are those and then the list.
    policy: Policy,
    canonical: Canonical,
    /// The phases the version declares, with its `current`.
    phases: PhaseOrder,
}

impl Version {
    fn of(policy: &Policy) -> Self {
        let canonical = canonical::canonical(policy);
        Self::with(canonical.version, policy, canonical)
    }

    /// The version stored as `text` under the name `hash`; `None` when the
    /// text does not read as a policy, which no version can then replace.
    fn read(hash: ViewHash, text: &str) -> Option<Self> {
        let mut map = SourceMap::new();
        let file = map.add_file(format!("{hash}.inkapolicy").into(), text.to_owned());
        let parse = super::parse(file, text);
        if !parse.errors.is_empty() {
            return None;
        }
        let canonical = canonical::canonical(&parse.policy);
        Some(Self::with(hash, &parse.policy, canonical))
    }

    fn with(hash: ViewHash, policy: &Policy, canonical: Canonical) -> Self {
        // A version whose phases do not read is an error of `inka check`;
        // it is read as one without phases, under which a rule that names
        // a phase is met by nothing.
        let phases = super::phases(policy)
            .ok()
            .and_then(|phases| PhaseOrder::new(&phases).ok())
            .or_else(|| PhaseOrder::new(&crate::manifest::PhasesSection::default()).ok())
            .expect("a project without phases has an order");
        Self {
            hash,
            name: hash.to_string(),
            policy: canonical::sorted(policy),
            canonical,
            phases,
        }
    }

    /// Whether the version has the part `name` with the hash `hash`.
    fn has(&self, name: &str, hash: ViewHash) -> bool {
        self.canonical
            .parts
            .iter()
            .any(|part| part.name == name && part.hash == hash)
    }

    /// Whether `record` is on a part of the version as the version has it.
    fn has_part_of(&self, record: &PartRecord) -> bool {
        self.has(&record.part().to_string(), record.view_hash())
    }

    /// Each part with what an `accept policy` rule selects it by.
    fn parts(&self) -> impl Iterator<Item = (&canonical::CanonicalPart, PolicyPart<'_>)> {
        let declarations = self
            .policy
            .declarations
            .iter()
            .map(PolicyPart::Declaration)
            .chain(std::iter::once(PolicyPart::List));
        self.canonical.parts.iter().zip(declarations)
    }
}

/// The versions the acceptances of the parts of `version` name as the one
/// it replaces, each once, as indices into `versions`; `None` is no
/// version. A version that is not among `versions` — not stored, or not
/// read — is left out: nothing can replace it.
fn replaced_by(
    version: &Version,
    versions: &[Version],
    parts: &[PartRecord],
) -> Vec<Option<usize>> {
    let mut found: Vec<Option<usize>> = Vec::new();
    for record in parts {
        if record.label() != Label::Accept || !version.has_part_of(record) {
            continue;
        }
        let replaced = match record.policy_hash() {
            None => None,
            Some(named) => match versions.iter().position(|other| other.name == named) {
                Some(index) => Some(index),
                None => continue,
            },
        };
        if !found.contains(&replaced) {
            found.push(replaced);
        }
    }
    found
}

/// The parts of `version` whose acceptances are missing for it to replace
/// `replaced`, or no version, in the canonical order of the parts: none
/// when it replaces it.
///
/// A part that `replaced` has with the same hash needs nothing. Any other
/// needs acceptances that name `replaced` and meet the `accept policy`
/// rules of `replaced` on the part, read at the `current` of `replaced`,
/// the reviewers holding the roles `held` gives them, which are those of
/// `replaced`; with no rule on it, or no version replaced, one acceptance
/// from anyone.
fn missing(
    version: &Version,
    replaced: Option<&Version>,
    parts: &[PartRecord],
    held: &Roles,
) -> Vec<MissingPart> {
    let rules = replaced.map(|replaced| PartRules::new(&replaced.policy, &replaced.phases));
    let named = replaced.map(|replaced| replaced.name.as_str());
    version
        .parts()
        .filter(|(part, _)| !replaced.is_some_and(|replaced| replaced.has(&part.name, part.hash)))
        .filter_map(|(part, selected_as)| {
            let acceptances = acceptances(&part.name, part.hash, named, parts);
            let unmet = rules
                .as_ref()
                .and_then(|rules| rules.unmet(selected_as, &acceptances, held));
            let rules = match unmet {
                Some(unmet) if unmet.is_empty() => return None,
                Some(unmet) => unmet,
                None if acceptances.is_empty() => Vec::new(),
                None => return None,
            };
            Some(MissingPart {
                part: part.name.clone(),
                rules,
            })
        })
        .collect()
}

/// The acceptances that count for the part `name` with the hash `hash`, to
/// replace the version `replaced` names: of the judgements on the part
/// with that hash that name that version, each reviewer's last, when it is
/// an accept.
///
/// The judgements that name another version are not read: an acceptance
/// given to replace one version is not taken back by a judgement on the
/// same text made to replace another.
fn acceptances<'r>(
    name: &str,
    hash: ViewHash,
    replaced: Option<&str>,
    parts: &'r [PartRecord],
) -> Vec<&'r PartRecord> {
    let mut last: Vec<&PartRecord> = Vec::new();
    let judgements = parts.iter().filter(|record| {
        is_judgement(record)
            && record.view_hash() == hash
            && record.policy_hash() == replaced
            && record.part().to_string() == name
    });
    for record in judgements {
        match last
            .iter_mut()
            .find(|earlier| same_reviewer(earlier, record))
        {
            Some(earlier) => *earlier = record,
            None => last.push(record),
        }
    }
    last.retain(|record| record.label() == Label::Accept);
    last
}

/// Whether a record on a part is a judgement on it: an accept, a hold, or
/// an abstain that refers to no hold, as on a node.
fn is_judgement(record: &PartRecord) -> bool {
    match record.label() {
        Label::Accept | Label::Hold => true,
        Label::Abstain => record.re().is_none(),
        Label::Release | Label::Resolved | Label::Dismiss => false,
    }
}

/// Whether two records on parts are from the same reviewer, as the counting
/// tells the reviewers of records on nodes apart
/// ([`crate::counting::same_approver`]).
fn same_reviewer(one: &PartRecord, other: &PartRecord) -> bool {
    match (one.signature(), other.signature()) {
        (None, None) => same_name(one.reviewer(), other.reviewer()),
        (Some(_), None) | (None, Some(_)) => false,
        (Some(_), Some(_)) => match (one.signer(), other.signer()) {
            (Some(a), Some(b)) => a.same_reviewer(b),
            _ => false,
        },
    }
}

/// The holds in force on the parts of `version`, in record order: those on
/// a part it has, with the hash it has it with, that no release refers to.
/// `hold` and `release` rules select nodes, so on a part every hold counts
/// and any one release ends it.
fn holds_on(version: &Version, parts: &[PartRecord]) -> Vec<PartHold> {
    parts
        .iter()
        .filter(|record| record.label() == Label::Hold && version.has_part_of(record))
        .filter(|hold| {
            let id = hold.id();
            !parts
                .iter()
                .any(|record| record.label() == Label::Release && record.re() == Some(id))
        })
        .map(|hold| PartHold {
            id: hold.id().to_string(),
            part: hold.part().to_string(),
            by: Judge {
                reviewer: hold.reviewer().to_owned(),
                display_name: hold.signer().map(|signer| signer.display_name().to_owned()),
                frontend: hold.frontend(),
            },
            comment: hold.comment().unwrap_or_default().to_owned(),
        })
        .collect()
}

/// The versions with which of them are formal: what is read to say which
/// version the one in the file replaces.
struct Tree<'a> {
    /// The version in the file first.
    versions: &'a [Version],
    formal: &'a [bool],
    parts: &'a [PartRecord],
    roles: &'a Roles,
}

impl Tree<'_> {
    /// Whether the version `index`, a formal one, replaces `replaced`.
    fn replaces_it(&self, index: usize, replaced: Option<usize>) -> bool {
        let replaced = replaced.map(|replaced| &self.versions[replaced]);
        missing(&self.versions[index], replaced, self.parts, self.roles).is_empty()
    }

    /// The versions the version `index` replaces: those its acceptances
    /// name that are formal, or none, and that it lacks nothing to replace.
    fn replaced_by(&self, index: usize) -> Vec<Option<usize>> {
        replaced_by(&self.versions[index], self.versions, self.parts)
            .into_iter()
            .filter(|replaced| replaced.is_none_or(|replaced| self.formal[replaced]))
            .filter(|replaced| self.replaces_it(index, *replaced))
            .collect()
    }

    /// The formal versions no formal version replaces, as indices.
    ///
    /// PROVISIONAL (#584, open question): the design names the version
    /// that is replaced as the one that was formal in the parent commit,
    /// which the records alone do not say. From the records, it is a
    /// formal version that nothing has replaced yet.
    fn tips(&self) -> Vec<usize> {
        let replaced: Vec<usize> = (0..self.versions.len())
            .filter(|&index| self.formal[index])
            .flat_map(|index| self.replaced_by(index))
            .flatten()
            .collect();
        (0..self.versions.len())
            .filter(|index| self.formal[*index] && !replaced.contains(index))
            .collect()
    }

    /// The version a record written now on a part of the version in the
    /// file names as replaced: for a version that is formal, the version
    /// it replaced, and for one that is not, the formal version nothing
    /// has replaced.
    ///
    /// PROVISIONAL (#584, open question): for a version that is formal
    /// already, the design does not say whether a record written now names
    /// the version it replaced, as here, or that version itself.
    fn replaces(&self) -> Replaces {
        let found: Vec<Option<usize>> = if self.formal[0] {
            self.replaced_by(0)
        } else {
            self.tips().into_iter().map(Some).collect()
        };
        let hash = |index: usize| self.versions[index].hash;
        match found.as_slice() {
            [] | [None] => Replaces::None,
            [Some(one)] => Replaces::Version(hash(*one)),
            _ => Replaces::Open(found.iter().map(|index| index.map(hash)).collect()),
        }
    }

    /// What the version in the file, which is not formal, lacks to replace
    /// each version it could: the formal versions nothing has replaced,
    /// then each other version — or none — that an acceptance of one of its
    /// parts names, when none of the first has that part with that hash.
    /// With no formal version at all, it could replace none: it is a first
    /// version.
    fn replacing(&self) -> Vec<Replacing> {
        let file = &self.versions[0];
        let tips = self.tips();
        let mut candidates: Vec<Option<usize>> = tips.iter().copied().map(Some).collect();
        for record in self.parts {
            if record.label() != Label::Accept || !file.has_part_of(record) {
                continue;
            }
            // An acceptance of a part a version nothing has replaced has
            // too was given when that part came in, and says nothing of
            // what the version in the file replaces.
            if tips
                .iter()
                .any(|&tip| self.versions[tip].has_part_of(record))
            {
                continue;
            }
            let named = match record.policy_hash() {
                None => None,
                Some(named) => {
                    let found = self.versions.iter().position(|other| other.name == named);
                    match found {
                        Some(index) if self.formal[index] => Some(index),
                        _ => continue,
                    }
                }
            };
            if !candidates.contains(&named) {
                candidates.push(named);
            }
        }
        if candidates.is_empty() {
            candidates.push(None);
        }
        candidates
            .into_iter()
            .map(|replaced| {
                let version = replaced.map(|replaced| &self.versions[replaced]);
                Replacing {
                    replaces: version.map(|version| version.name.clone()),
                    missing: missing(file, version, self.parts, self.roles),
                }
            })
            .collect()
    }
}

/// What every front end says of a policy that is not formal, one line
/// each: that the policy is not accepted, then, for each version it could
/// replace, the parts whose acceptances are missing, then the holds in
/// force on its parts.
///
/// PROVISIONAL (#584, open question): the design says what is reported,
/// and not in which words.
#[must_use]
pub fn not_formal_lines(not_formal: &NotFormal) -> Vec<String> {
    let mut lines = vec![format!(
        "the policy is not accepted: its version {} is not formal",
        not_formal.version
    )];
    for replacing in &not_formal.replacing {
        let replaced = match &replacing.replaces {
            Some(version) => format!("to replace {version}"),
            None => "under no policy".to_owned(),
        };
        if replacing.missing.is_empty() {
            lines.push(format!("  {replaced}: no acceptance is missing"));
            continue;
        }
        lines.push(format!("  {replaced}, acceptances are missing of:"));
        for part in &replacing.missing {
            lines.push(format!("    {}", missing_part(part)));
        }
    }
    for hold in &not_formal.holds {
        lines.push(format!("  {}", part_hold(hold)));
    }
    lines
}

/// One part whose acceptances are missing, as every front end says it: the
/// part, and each rule of the replaced version its acceptances do not
/// meet, or that it has no acceptance.
#[must_use]
pub fn missing_part(part: &MissingPart) -> String {
    if part.rules.is_empty() {
        return format!("{}: no acceptance", part.part);
    }
    let rules: Vec<String> = part
        .rules
        .iter()
        .map(|rule| format!("the acceptances do not meet the rule `{rule}` of that version"))
        .collect();
    format!("{}: {}", part.part, rules.join("; "))
}

/// One hold in force on a part, as every front end says it.
#[must_use]
pub fn part_hold(hold: &PartHold) -> String {
    format!("{}: on hold by {}: {}", hold.part, hold.by, hold.comment)
}

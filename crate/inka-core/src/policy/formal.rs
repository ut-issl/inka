//! Which versions of the policy are formal, and what the version in the
//! file still lacks (`docs/en/design/policy-language.md` → Reviewing the
//! policy).
//!
//! A version V is *formal* exactly when there is a replaced version P —
//! none, or a version that is itself formal — that an acceptance on a part
//! of V names, such that every part of V either is in P with the same
//! hash, or has acceptances that name P and meet P's `accept policy` rules,
//! with P's roles. The first version, and a restart, replace none: their
//! acceptances name no version, and `any(1)` is asked of each part.
//!
//! Everything is read from the policy in the file, the versions stored
//! beside the records, and the records on parts. No version is compared
//! with another in order or by time, and a record is data anyone who can
//! write to the repository can add: what is decided here holds for any set
//! of well-formed records. Nothing here finds a latest version, orders
//! branches, or says which of several formal versions a change should
//! replace: a record states the version it replaces, and whether it was
//! the one to state is asked by the check against the history, not here.
//!
//! The formal versions are found as a least fixed point, starting from
//! none: a version is added when it replaces no version or one found
//! already, until no version is added. Versions whose acceptances name each
//! other in a circle are therefore never formal by that alone, and the
//! order in which the versions are read changes nothing.
//!
//! A hold in force on a part names a version. That version, when it is
//! formal, and the versions it rests on stay formal; every other version
//! that has the part with that hash is kept from being formal until the
//! hold is released. That too needs no order: which versions a version
//! rests on is read from the acceptances. A version one hold lets stay is
//! still kept out by another hold that does not: stopping wins, and nothing
//! says which of two holds from two branches came after the version the
//! other names was formal.
//!
//! The roles of a reviewer are read from the formal versions
//! ([`Formality::roles`]): "rules from now, roles from then".

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::eval::PhaseOrder;
use crate::hash::ViewHash;
use crate::judge::Judge;
use crate::record::node::{Label, same_name};
use crate::record::part::PartRecord;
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
    /// The holds in force on the parts of the version in the file, whether
    /// or not they keep it from being formal.
    holds: Vec<PartHold>,
    /// The formal versions, by their hashes.
    formal: Vec<ViewHash>,
}

/// The version of the policy in the file is not formal: what it lacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct NotFormal {
    /// The hash of the version in the file.
    pub version: String,
    /// Each version that an acceptance of one of its parts names as the one
    /// it replaces, in record order, with what it lacks to replace that
    /// one. Empty when no acceptance names one yet.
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
    /// Whether the version named is formal; `true` for none. A version that
    /// is not formal cannot be replaced, whatever the acceptances.
    pub formal: bool,
    /// The holds in force on the parts of the version named that keep it
    /// from being formal, in record order.
    pub kept_out_by: Vec<PartHold>,
    /// The holds in force that keep the version named from being formal
    /// through a version it rests on: for each such version that a hold
    /// keeps out, the holds on its parts that do. Empty when the version
    /// named would not be formal were there no hold.
    pub kept_out_through: Vec<KeptOutThrough>,
    /// The parts whose acceptances are missing, in the canonical order of
    /// the parts. Empty when the version named is not formal: what it
    /// would ask is not read.
    pub missing: Vec<MissingPart>,
}

/// A version that a version named as replaced rests on, which holds keep
/// from being formal, and with it the version named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct KeptOutThrough {
    /// The hash of the version the holds are on parts of.
    pub version: String,
    /// The holds in force that keep that version from being formal, in
    /// record order.
    pub holds: Vec<PartHold>,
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
    /// Whether one of those rules asks `eval-clean`, and that is among
    /// what is missing: no acceptance of the part that the rule counts is
    /// recorded, and one is recorded only while the evaluation passes
    /// (`policy-language.md` → `eval-clean`). Left out when it is not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub eval_clean: bool,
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
        let versions = versions_of(Some(file), records);

        // What would be formal were there no hold: what a hold is read in,
        // to say which versions the version it names rests on.
        let free = vec![false; versions.len()];
        let (without_holds, roles) = fixed_point(&versions, parts, &free);
        let in_force = holds_in_force(parts);
        // Read for the holds in force alone, and costs a fixed point for
        // each formal version: with no hold in force it is not computed.
        let needed = if in_force.is_empty() {
            vec![vec![false; versions.len()]; versions.len()]
        } else {
            needed_by(&versions, parts, &free, &without_holds)
        };
        let replaced = replaced_directly(&versions, &without_holds, parts, &roles, &needed);
        let unheld = Unheld {
            versions: &versions,
            formal: &without_holds,
            replaced: &replaced,
        };
        // The holds in force that keep the version `index` from being
        // formal.
        let keeping_out = |index: usize| unheld.keeping_out(index, &in_force);
        let kept_out: Vec<bool> = (0..versions.len())
            .map(|index| keeping_out(index).next().is_some())
            .collect();
        let (formal, roles) = if kept_out.contains(&true) {
            fixed_point(&versions, parts, &kept_out)
        } else {
            (without_holds.clone(), roles.clone())
        };

        let holds: Vec<PartHold> = in_force
            .iter()
            .filter(|hold| versions[0].has_part_of(hold))
            .map(|hold| part_hold_of(hold))
            .collect();
        // The versions the version `index`, which is not formal, rests on
        // that a hold keeps out, each with the holds that do: what it would
        // be formal by were there no hold, followed through the versions
        // that are not formal. A version that is formal all the same is not
        // followed: nothing it rests on keeps `index` out.
        let kept_out_through = |index: usize| -> Vec<KeptOutThrough> {
            let mut through = unheld.reaches(index, |replaced| !formal[replaced]);
            through.sort_unstable();
            through
                .into_iter()
                .filter(|through| kept_out[*through])
                .map(|through| KeptOutThrough {
                    version: versions[through].name.clone(),
                    holds: keeping_out(through).map(part_hold_of).collect(),
                })
                .collect()
        };
        let not_formal = (!formal[0]).then(|| NotFormal {
            version: versions[0].name.clone(),
            replacing: replacing(&versions, &formal, parts, &roles, |index| {
                (
                    keeping_out(index).map(part_hold_of).collect(),
                    kept_out_through(index),
                )
            }),
            holds: holds.clone(),
        });
        let formal = versions
            .iter()
            .zip(&formal)
            .filter(|(_, formal)| **formal)
            .map(|(version, _)| version.hash)
            .collect();
        Self {
            roles: Arc::new(roles),
            not_formal,
            holds,
            formal,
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

    /// The holds in force on the parts of the version of the policy in the
    /// file, in record order. A version that was formal when a hold was
    /// written stays formal, and the hold is reported all the same.
    #[must_use]
    pub fn holds(&self) -> &[PartHold] {
        &self.holds
    }

    /// The parts of `policy`, the policy in the file, whose acceptances
    /// are missing for it to replace `replaced`, a stored version, or no
    /// version, in the canonical order of the parts: what a review of the
    /// policy says of a version that is stated as the one replaced, whether
    /// or not an acceptance names it yet ([`NotFormal::replacing`] reports
    /// only the versions the acceptances name).
    ///
    /// `None` when `replaced` names a version that is not formal, which
    /// nothing can replace, or `policy` does not read. `records` are those
    /// this was decided from.
    #[must_use]
    pub fn missing_to_replace(
        &self,
        policy: &Canonical,
        records: &Records,
        replaced: Option<ViewHash>,
    ) -> Option<Vec<MissingPart>> {
        let file = Version::read(policy.version, &policy.text)?;
        let replaced = match replaced {
            Some(hash) if self.is_formal(hash) => {
                let (_, text) = (records.versions().iter()).find(|(name, _)| *name == hash)?;
                Some(Version::read(hash, text)?)
            }
            Some(_) => return None,
            None => None,
        };
        Some(missing(
            &file,
            replaced.as_ref(),
            records.on_parts(),
            &self.roles,
        ))
    }

    /// Whether `version` is a formal version of the policy: the version in
    /// the file or a stored one. What a record on a part may name as the
    /// version it replaces ([`crate::recording::Replaced`]).
    #[must_use]
    pub fn is_formal(&self, version: ViewHash) -> bool {
        self.formal.contains(&version)
    }
}

/// How the versions of the policy stand in one state of the project, a
/// commit: what the check against the history reads of it
/// ([`crate::history`]).
///
/// Two facts, which the state gives by itself, from its policy file, its
/// stored versions and its records on parts, as the evaluation reads them:
/// which versions are formal in it, and which versions a version rests on.
/// Nothing here says which version is the latest, or which one a change
/// should replace: the check compares what a commit says with what its
/// parents say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    file: Option<String>,
    /// The formal versions, the holds in force counted.
    formal: Vec<String>,
    /// The versions that are formal by their acceptances, whatever hold is
    /// in force.
    accepted: Vec<String>,
    /// Each version that is formal by its acceptances with a version it
    /// rests on.
    rests_on: Vec<(String, String)>,
    /// The names of the parts of the formal versions, the holds in force
    /// counted, each once.
    formal_parts: Vec<String>,
}

impl Standing {
    /// How the versions stand with `policy`, the text of the policy file,
    /// and `records`; with no text, what is formal is read from the stored
    /// versions alone.
    ///
    /// `None` when there is a text and it does not read as the policy of a
    /// project: it does not parse, or its phases do not read. The
    /// evaluation does not load such a file, and no version stands in its
    /// place: how the versions stand in the state is then not known, which
    /// is another thing than a state without a policy file. A stored
    /// version is read as the evaluation reads it, which passes over one
    /// that does not parse.
    #[must_use]
    pub fn of(policy: Option<&str>, records: &Records) -> Option<Self> {
        let file = match policy {
            Some(text) => {
                let mut map = SourceMap::new();
                let file = map.add_file("policy.inkapolicy".into(), text.to_owned());
                let parse = super::parse(file, text);
                if !parse.errors.is_empty() || super::phases(&parse.policy).is_err() {
                    return None;
                }
                Some(Version::of(&parse.policy))
            }
            None => None,
        };
        let has_file = file.is_some();
        let parts = records.on_parts();
        let versions = versions_of(file, records);

        let free = vec![false; versions.len()];
        let (without_holds, roles) = fixed_point(&versions, parts, &free);
        let needed = needed_by(&versions, parts, &free, &without_holds);
        let replaced = replaced_directly(&versions, &without_holds, parts, &roles, &needed);
        let unheld = Unheld {
            versions: &versions,
            formal: &without_holds,
            replaced: &replaced,
        };
        let in_force = holds_in_force(parts);
        let kept_out: Vec<bool> = (0..versions.len())
            .map(|index| unheld.keeping_out(index, &in_force).next().is_some())
            .collect();
        let formal = if kept_out.contains(&true) {
            fixed_point(&versions, parts, &kept_out).0
        } else {
            without_holds.clone()
        };

        let names = |which: &[bool]| -> Vec<String> {
            versions
                .iter()
                .zip(which)
                .filter(|(_, which)| **which)
                .map(|(version, _)| version.name.clone())
                .collect()
        };
        // What rests on what is read without the holds: a hold keeps a
        // version from being formal, and does not undo what it replaced.
        let rests_on = (0..versions.len())
            .filter(|index| without_holds[*index])
            .flat_map(|index| {
                let above = &versions[index].name;
                unheld
                    .rests_on(index)
                    .into_iter()
                    .map(|below| (above.clone(), versions[below].name.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut formal_parts: Vec<String> = (versions.iter().zip(&formal))
            .filter(|(_, formal)| **formal)
            .flat_map(|(version, _)| version.canonical.parts.iter())
            .map(|part| part.name.clone())
            .collect();
        formal_parts.sort_unstable();
        formal_parts.dedup();
        Some(Self {
            file: has_file.then(|| versions[0].name.clone()),
            formal: names(&formal),
            accepted: names(&without_holds),
            rests_on,
            formal_parts,
        })
    }

    /// The version of the policy in the file, by its hash as a record
    /// spells it; `None` without a policy file.
    #[must_use]
    pub fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }

    /// The formal versions, the holds in force counted: a version a hold
    /// keeps from being formal becomes formal in the commit that releases
    /// the hold. The check against the history reads both sides of a step
    /// by this one rule.
    #[must_use]
    pub fn formal(&self) -> &[String] {
        &self.formal
    }

    /// Whether `version` is formal ([`Standing::formal`]).
    #[must_use]
    pub fn is_formal(&self, version: &str) -> bool {
        self.formal.iter().any(|formal| formal == version)
    }

    /// Whether `version` is formal by its acceptances, whatever hold is in
    /// force: what a hold on a part that names it lets stay formal. A hold
    /// that names no version, or one that is not formal so, lets none stay.
    #[must_use]
    pub fn is_formal_by_its_acceptances(&self, version: &str) -> bool {
        self.accepted.iter().any(|accepted| accepted == version)
    }

    /// Whether a formal version ([`Standing::formal`]) has a part named
    /// `part`, as a record names it, whatever its text.
    #[must_use]
    pub fn a_formal_version_has(&self, part: &str) -> bool {
        self.formal_parts.iter().any(|name| name == part)
    }

    /// The version in the file, when it is formal.
    #[must_use]
    pub fn formal_file(&self) -> Option<&str> {
        self.file().filter(|file| self.is_formal(file))
    }

    /// The version in force in the state: what the version in the file of
    /// a commit that has this state as its first parent continues from
    /// ([`crate::history`]). The version in the file, when it is formal.
    /// Where the version in the file is not formal, a proposed change, or
    /// there is no file, the state does not say by itself which formal
    /// version the proposal was made on: the formal versions that have not
    /// been replaced are given ([`Standing::replaced`]), all of them, in
    /// most states one. None in a state without a formal version.
    #[must_use]
    pub fn in_force(&self) -> Vec<&str> {
        match self.formal_file() {
            Some(file) => vec![file],
            None => (self.formal.iter())
                .map(String::as_str)
                .filter(|formal| !self.replaced(formal))
                .collect(),
        }
    }

    /// Whether the version `version` rests on the version `on`: it
    /// replaced it, directly or through other versions. Read from the
    /// acceptances, without the holds; nothing compares two versions by
    /// time.
    #[must_use]
    pub fn rests_on(&self, version: &str, on: &str) -> bool {
        self.rests_on
            .iter()
            .any(|(above, below)| above == version && below == on)
    }

    /// Whether `version` has been replaced: a formal version, other than
    /// it, rests on it, and it is not the version in the file, formal
    /// there. A version that is put back in the file and is formal is the
    /// policy again, whatever rests on it: putting it back fails the step
    /// that does it, and no step after it.
    #[must_use]
    pub fn replaced(&self, version: &str) -> bool {
        self.formal_file() != Some(version)
            && self
                .formal
                .iter()
                .any(|formal| formal != version && self.rests_on(formal, version))
    }

    /// Whether a restart left `version` behind: the version in the file is
    /// formal, and `version` is formal by its acceptances and has nothing
    /// in common with it — neither rests on the other, and they rest on no
    /// same version. The version in the file was then accepted again under
    /// no policy, and `version` was formal before it: which of the two was
    /// there first is not read from the store, which has no order; it is
    /// the one the file has left. Two branches that each replaced the same
    /// version have that version in common, and neither is left behind.
    #[must_use]
    pub fn left_behind(&self, version: &str) -> bool {
        let Some(file) = self.formal_file() else {
            return false;
        };
        let accepted = |version: &str| self.accepted.iter().any(|name| name == version);
        let reaches = |from: &str, to: &str| from == to || self.rests_on(from, to);
        version != file
            && accepted(version)
            && accepted(file)
            && !self
                .accepted
                .iter()
                .any(|common| reaches(version, common) && reaches(file, common))
    }
}

/// The version in the file, when there is one, and after it the versions
/// stored beside `records`, each once, those that read as a policy.
fn versions_of(file: Option<Version>, records: &Records) -> Vec<Version> {
    let mut versions: Vec<Version> = file.into_iter().collect();
    for (hash, text) in records.versions() {
        if versions.iter().all(|version| version.hash != *hash)
            && let Some(version) = Version::read(*hash, text)
        {
            versions.push(version);
        }
    }
    versions
}

/// The formal versions of `versions`, as a least fixed point from none: a
/// version is formal when it replaces no version, or one found formal
/// already, and is not among `kept_out`, those a hold keeps from being
/// formal. With them, the roles of each.
fn fixed_point(
    versions: &[Version],
    parts: &[PartRecord],
    kept_out: &[bool],
) -> (Vec<bool>, Roles) {
    let mut formal = vec![false; versions.len()];
    let mut held = Roles::default();
    loop {
        let mut added = false;
        for index in 0..versions.len() {
            if formal[index] || kept_out[index] {
                continue;
            }
            let version = &versions[index];
            let replaces_one = replaced_by(version, versions, parts)
                .into_iter()
                .filter(|replaced| replaced.is_none_or(|replaced| formal[replaced]))
                .any(|replaced| {
                    let replaced = replaced.map(|replaced| &versions[replaced]);
                    missing(version, replaced, parts, &held).is_empty()
                });
            if replaces_one {
                formal[index] = true;
                held.add(version.hash, &version.policy);
                added = true;
            }
        }
        if !added {
            return (formal, held);
        }
    }
}

/// For each version, the formal versions that are formal only with it: a
/// version `n` is among those of `v` when, `v` taken away, `n` is no longer
/// found formal. Such a version rests on `v` whatever else the records
/// say, so `v` does not rest on it.
///
/// This is read only to say what a hold protects ([`Unheld::rests_on`]),
/// and changes nothing of which versions are formal. A later version may
/// take back a part as an earlier version had it, and the acceptance of
/// that part, which names the version being replaced, is then on a part of
/// the earlier version too: read alone, the earlier version rests on the
/// later one, and a hold that names the earlier would let the later stay.
/// The earlier one is formal without the later, and the later is not
/// without the earlier, which tells the two apart without an order. Where
/// each of two versions is formal without the other, both are read.
fn needed_by(
    versions: &[Version],
    parts: &[PartRecord],
    kept_out: &[bool],
    formal: &[bool],
) -> Vec<Vec<bool>> {
    (0..versions.len())
        .map(|taken| {
            if !formal[taken] {
                return vec![false; versions.len()];
            }
            let mut without = kept_out.to_vec();
            without[taken] = true;
            let (still, _) = fixed_point(versions, parts, &without);
            (0..versions.len())
                .map(|other| other != taken && formal[other] && !still[other])
                .collect()
        })
        .collect()
}

/// One version of the policy, as it is read to decide what is formal.
#[derive(Debug)]
struct Version {
    hash: ViewHash,
    /// The hash as it is reported. A record may spell it otherwise, in
    /// uppercase hex, so a version is found and compared by `hash`.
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
        let replaced = match record.policy_version() {
            None => None,
            // A record on a part of a version that is formal names that
            // version itself, which says nothing of what it replaces.
            Some(named) if named == version.hash => continue,
            Some(named) => match versions.iter().position(|other| other.hash == named) {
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
    let named = replaced.map(|replaced| replaced.hash);
    version
        .parts()
        .filter(|(part, _)| !replaced.is_some_and(|replaced| replaced.has(&part.name, part.hash)))
        .filter_map(|(part, selected_as)| {
            let acceptances = acceptances(&part.name, part.hash, named, parts);
            let unmet = rules
                .as_ref()
                .and_then(|rules| rules.unmet(selected_as, &acceptances, held));
            let (rules, eval_clean) = match unmet {
                Some(unmet) if unmet.rules.is_empty() => return None,
                Some(unmet) => (unmet.rules, unmet.eval_clean),
                None if acceptances.is_empty() => (Vec::new(), false),
                None => return None,
            };
            Some(MissingPart {
                part: part.name.clone(),
                rules,
                eval_clean,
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
    replaced: Option<ViewHash>,
    parts: &'r [PartRecord],
) -> Vec<&'r PartRecord> {
    let mut last: Vec<&PartRecord> = Vec::new();
    let judgements = parts.iter().filter(|record| {
        is_judgement(record)
            && record.view_hash() == hash
            && record.policy_version() == replaced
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
/// ([`crate::counting::same_reviewer`]).
pub(super) fn same_reviewer(one: &PartRecord, other: &PartRecord) -> bool {
    match (one.signature(), other.signature()) {
        (None, None) => same_name(one.reviewer(), other.reviewer()),
        (Some(_), None) | (None, Some(_)) => false,
        (Some(_), Some(_)) => match (one.signer(), other.signer()) {
            (Some(a), Some(b)) => a.same_reviewer(b),
            _ => false,
        },
    }
}

/// The holds on parts that are in force, in record order: those no release
/// refers to. `hold` and `release` rules select nodes, so on a part every
/// hold counts and any one release ends it.
fn holds_in_force(parts: &[PartRecord]) -> Vec<&PartRecord> {
    parts
        .iter()
        .filter(|record| record.label() == Label::Hold)
        .filter(|hold| {
            let id = hold.id();
            !parts
                .iter()
                .any(|record| record.label() == Label::Release && record.re() == Some(id))
        })
        .collect()
}

/// The hold on a part `hold`, as it is reported.
fn part_hold_of(hold: &PartRecord) -> PartHold {
    PartHold {
        id: hold.id().to_string(),
        part: hold.part().to_string(),
        by: Judge {
            reviewer: hold.reviewer().to_owned(),
            display_name: hold.signer().map(|signer| signer.display_name().to_owned()),
            frontend: hold.frontend(),
        },
        comment: hold.comment().unwrap_or_default().to_owned(),
    }
}

/// The versions with which of them would be formal were there no hold:
/// what a hold in force is read in, to say which versions stay formal
/// under it.
#[derive(Clone, Copy)]
struct Unheld<'a> {
    /// The version in the file first.
    versions: &'a [Version],
    formal: &'a [bool],
    /// For each version, the versions it replaced
    /// ([`replaced_directly`]): read once, and followed by every walk.
    replaced: &'a [Vec<usize>],
}

/// For each of `versions`, the versions it replaced, were there no hold:
/// those its acceptances among `parts` name that are `formal`, and that it
/// lacks nothing to replace, the reviewers holding the roles `roles` gives
/// them. A version that is formal only with it (`needed`, [`needed_by`])
/// is not one of them: it rests on that version, and an acceptance that
/// names it, of a part that version has, was given to a later version that
/// took that part back.
fn replaced_directly(
    versions: &[Version],
    formal: &[bool],
    parts: &[PartRecord],
    roles: &Roles,
    needed: &[Vec<bool>],
) -> Vec<Vec<usize>> {
    (0..versions.len())
        .map(|index| {
            replaced_by(&versions[index], versions, parts)
                .into_iter()
                .flatten()
                .filter(|replaced| formal[*replaced] && !needed[index][*replaced])
                .filter(|replaced| {
                    let replaced = Some(&versions[*replaced]);
                    missing(&versions[index], replaced, parts, roles).is_empty()
                })
                .collect()
        })
        .collect()
}

impl Unheld<'_> {
    /// The versions the version `index` rests on: those it replaced, those
    /// they replaced, and so on, each once.
    fn rests_on(&self, index: usize) -> Vec<usize> {
        self.reaches(index, |_| true)
    }

    /// The versions the version `index` rests on that are reached from it
    /// through versions `followed` takes alone: of those it replaced, the
    /// ones `followed` takes, of those they replaced, the same, and so on,
    /// each once.
    fn reaches(&self, index: usize, followed: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        let mut pending = vec![index];
        while let Some(next) = pending.pop() {
            for &replaced in &self.replaced[next] {
                if replaced != index && followed(replaced) && !found.contains(&replaced) {
                    found.push(replaced);
                    pending.push(replaced);
                }
            }
        }
        found
    }

    /// The holds of `in_force`, the holds in force, that keep the version
    /// `index` from being formal: those on a part the version has, under
    /// which it does not stay.
    fn keeping_out<'h>(
        self,
        index: usize,
        in_force: &'h [&'h PartRecord],
    ) -> impl Iterator<Item = &'h PartRecord> {
        let version = &self.versions[index];
        in_force.iter().copied().filter(move |hold| {
            version.has_part_of(hold) && !self.stays_under(hold).contains(&index)
        })
    }

    /// The versions that stay formal under `hold`, a hold in force on a
    /// part: the version it names, when that one is formal, and the
    /// versions that one rests on. None when it names no version, or one
    /// that is not formal.
    fn stays_under(&self, hold: &PartRecord) -> Vec<usize> {
        let named = hold.policy_version().and_then(|named| {
            self.versions
                .iter()
                .position(|version| version.hash == named)
        });
        match named {
            Some(named) if self.formal[named] => {
                let mut staying = self.rests_on(named);
                staying.push(named);
                staying
            }
            _ => Vec::new(),
        }
    }
}

/// What the version in the file, `versions[0]`, which is not formal, lacks
/// to replace each version that an acceptance of one of its parts names, in
/// record order; `formal` says which of `versions` are formal, `roles` are
/// theirs, and `kept_out` gives the holds in force that keep a version
/// from being formal: those on its own parts, and those on the parts of
/// the versions it rests on.
///
/// Nothing is chosen here: only what the records name is reported. An
/// acceptance names a version as the one replaced when that version does
/// not have the part with that hash; one that names the version that has
/// it was recorded on that version, once it was formal. An acceptance that
/// names no version is read so when no formal version has the part with
/// that hash: the acceptances of a first version stay on the parts later
/// versions keep, and say nothing of a restart.
fn replacing(
    versions: &[Version],
    formal: &[bool],
    parts: &[PartRecord],
    roles: &Roles,
    kept_out: impl Fn(usize) -> (Vec<PartHold>, Vec<KeptOutThrough>),
) -> Vec<Replacing> {
    let file = &versions[0];
    let mut named: Vec<Option<ViewHash>> = Vec::new();
    for record in parts {
        if record.label() != Label::Accept || !file.has_part_of(record) {
            continue;
        }
        let version = record.policy_version();
        let unchanged = match version {
            None => versions
                .iter()
                .zip(formal)
                .any(|(other, formal)| *formal && other.has_part_of(record)),
            Some(version) => versions
                .iter()
                .any(|other| other.hash == version && other.has_part_of(record)),
        };
        if !unchanged && !named.contains(&version) {
            named.push(version);
        }
    }
    named
        .into_iter()
        .map(|version| {
            let Some(version) = version else {
                return Replacing {
                    replaces: None,
                    formal: true,
                    kept_out_by: Vec::new(),
                    kept_out_through: Vec::new(),
                    missing: missing(file, None, parts, roles),
                };
            };
            let index = versions.iter().position(|other| other.hash == version);
            match index {
                Some(index) if formal[index] => Replacing {
                    replaces: Some(versions[index].name.clone()),
                    formal: true,
                    kept_out_by: Vec::new(),
                    kept_out_through: Vec::new(),
                    missing: missing(file, Some(&versions[index]), parts, roles),
                },
                // Not formal, or not stored: nothing can replace it.
                _ => {
                    let (kept_out_by, kept_out_through) = index.map(&kept_out).unwrap_or_default();
                    Replacing {
                        replaces: Some(version.to_string()),
                        formal: false,
                        kept_out_by,
                        kept_out_through,
                        missing: Vec::new(),
                    }
                }
            }
        })
        .collect()
}

/// What every front end says of a policy that is not formal, one line
/// each: that the policy is not accepted, then, for each version an
/// acceptance of its parts names as the one it replaces, the parts whose
/// acceptances are missing, or that the version named is not formal with
/// the holds that keep it out, those on its own parts and then, under
/// each version it rests on that holds keep out, those on the parts of that
/// one; that none is named yet when none is; then the holds in force on
/// its parts.
#[must_use]
pub fn not_formal_lines(not_formal: &NotFormal) -> Vec<String> {
    let mut lines = vec![format!(
        "the policy is not accepted: its version {} is not formal",
        not_formal.version
    )];
    if not_formal.replacing.is_empty() {
        lines.push(NONE_NAMED.to_owned());
    }
    for replacing in &not_formal.replacing {
        let replaced = match &replacing.replaces {
            Some(version) => format!("to replace {version}"),
            None => "under no policy".to_owned(),
        };
        if !replacing.formal {
            if replacing.kept_out_by.is_empty() && replacing.kept_out_through.is_empty() {
                lines.push(format!("  {replaced}: that version is not formal"));
                continue;
            }
            lines.push(format!(
                "  {replaced}: that version is not formal, kept out by:"
            ));
            for hold in &replacing.kept_out_by {
                lines.push(format!("    {}", part_hold(hold)));
            }
            for through in &replacing.kept_out_through {
                lines.push(format!(
                    "    through {}, a version it rests on:",
                    through.version
                ));
                for hold in &through.holds {
                    lines.push(format!("      {}", part_hold(hold)));
                }
            }
            continue;
        }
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

/// What [`not_formal_lines`] says when no acceptance of a part of the
/// version in the file names a version it replaces.
const NONE_NAMED: &str = "  no acceptance of a part names a version to replace yet";

/// What every front end says of the holds in force on parts of a policy
/// that is formal, one line each: that the policy stays formal, then the
/// holds. Nothing when there is none.
#[must_use]
pub fn formal_holds_lines(holds: &[PartHold]) -> Vec<String> {
    if holds.is_empty() {
        return Vec::new();
    }
    std::iter::once("the policy stays formal, with parts on hold:".to_owned())
        .chain(holds.iter().map(|hold| format!("  {}", part_hold(hold))))
        .collect()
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
        .chain(part.eval_clean.then(|| EVAL_CLEAN_MISSING.to_owned()))
        .collect();
    format!("{}: {}", part.part, rules.join("; "))
}

/// What [`missing_part`] says when `eval-clean` is among what the
/// acceptances of a part lack.
pub const EVAL_CLEAN_MISSING: &str = "`eval-clean` is not met: no acceptance of it is recorded \
     yet, and one is recorded only while the evaluation passes";

/// One hold in force on a part, as every front end says it.
#[must_use]
pub fn part_hold(hold: &PartHold) -> String {
    format!("{}: on hold by {}: {}", hold.part, hold.by, hold.comment)
}

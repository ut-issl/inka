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
//! A hold in force on a part names the version that was formal when it was
//! written. That version, and the versions it rests on, stay formal; every
//! other version that has the part with that hash is kept from being
//! formal until the hold is released. That too needs no order: which
//! versions a version rests on is read from the tree. A version one hold
//! lets stay is still kept out by another hold that does not: stopping
//! wins, and nothing says which of two holds from two branches came after
//! the version the other names was formal.
//!
//! In the tree, a version does not replace one that is formal only with
//! it ([`needed_by`]): an acceptance of a part taken back as an earlier
//! version had it would otherwise read as that earlier version replacing
//! the later one.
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
    /// The holds in force on the parts of the version in the file, whether
    /// or not they keep it from being formal.
    holds: Vec<PartHold>,
    /// The version the version in the file replaces.
    replaces: Option<Replaces>,
}

/// The version a record written now on a part of the policy in the file
/// names with its `policy_hash` (`spec.md` → Records (v3)), as the stored
/// versions and the records say it.
///
/// While the version in the file is not formal, it is the version being
/// replaced: a formal version that no formal version has replaced. Once
/// the version in the file is formal, it is that version itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replaces {
    /// No version: no version is formal, so the policy in the file is a
    /// first version.
    None,
    /// The one version.
    Version(ViewHash),
    /// More than one version could be the one replaced, and nothing in the
    /// store chooses between them: the reviewer does.
    Open(Vec<ViewHash>),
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
        let versions = versions_of(Some(file), records);
        let in_force = holds_in_force(parts);
        let (_, (formal, roles, needed)) = formal_of(&versions, parts, &in_force);

        let tree = Tree {
            versions: &versions,
            formal: &formal,
            parts,
            roles: &roles,
            needed: &needed,
        };
        let replaces = tree.replaces();
        let holds: Vec<PartHold> = in_force
            .iter()
            .filter(|hold| versions[0].has_part_of(hold))
            .map(|hold| part_hold_of(hold))
            .collect();
        let not_formal = (!formal[0]).then(|| NotFormal {
            version: versions[0].name.clone(),
            replacing: tree.replacing(),
            holds: holds.clone(),
        });
        Self {
            roles: Arc::new(roles),
            not_formal,
            holds,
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

    /// The holds in force on the parts of the version of the policy in the
    /// file, in record order. A version that was formal when a hold was
    /// written stays formal, and the hold is reported all the same.
    #[must_use]
    pub fn holds(&self) -> &[PartHold] {
        &self.holds
    }

    /// The version a record on a part of the policy in the file names, as
    /// the stored versions and the records say it; `None` in a project
    /// without a policy.
    #[must_use]
    pub fn replaces(&self) -> Option<&Replaces> {
        self.replaces.as_ref()
    }
}

/// How the versions of the policy stand in one commit: what the check
/// against the history reads of it ([`crate::history`]).
///
/// The evaluation reads no history to say which version is formal. The
/// check against the history reads the same of each commit, and compares
/// what a commit says with what its parents say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    file: Option<String>,
    file_is_formal: bool,
    formal: Vec<String>,
    /// Every version that is formal by its acceptances, whatever hold is in
    /// force.
    accepted: Vec<String>,
    rests_on: Vec<(String, String)>,
}

impl Standing {
    /// How the versions stand with `policy`, the text of the policy file,
    /// and `records`. A text that does not read as a policy is no version,
    /// as no file is: what is formal is then read from the stored versions
    /// alone.
    #[must_use]
    pub fn of(policy: Option<&str>, records: &Records) -> Self {
        let file = policy.and_then(|text| {
            let mut map = SourceMap::new();
            let file = map.add_file("policy.inkapolicy".into(), text.to_owned());
            let parse = super::parse(file, text);
            parse.errors.is_empty().then(|| Version::of(&parse.policy))
        });
        let has_file = file.is_some();
        let parts = records.on_parts();
        let versions = versions_of(file, records);
        let in_force = holds_in_force(parts);
        let ((without_holds, unheld_roles, unheld_needed), (formal, roles, needed)) =
            formal_of(&versions, parts, &in_force);
        let tree = Tree {
            versions: &versions,
            formal: &formal,
            parts,
            roles: &roles,
            needed: &needed,
        };
        let now: Vec<usize> = if !has_file {
            tree.tips()
        } else if formal[0] {
            vec![0]
        } else {
            tree.candidates().into_iter().flatten().collect()
        };
        // The order is read without the holds: a hold keeps a version from
        // being formal, and does not make an older version a newer one.
        let unheld = Tree {
            versions: &versions,
            formal: &without_holds,
            parts,
            roles: &unheld_roles,
            needed: &unheld_needed,
        };
        let rests_on = (0..versions.len())
            .filter(|index| without_holds[*index])
            .flat_map(|index| {
                let newer = &versions[index].name;
                unheld
                    .rests_on(index)
                    .into_iter()
                    .map(|older| (versions[older].name.clone(), newer.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        Self {
            file: has_file.then(|| versions[0].name.clone()),
            file_is_formal: has_file && formal[0],
            formal: now
                .into_iter()
                .map(|index| versions[index].name.clone())
                .collect(),
            accepted: (0..versions.len())
                .filter(|index| without_holds[*index])
                .map(|index| versions[index].name.clone())
                .collect(),
            rests_on,
        }
    }

    /// The version of the policy in the file, by its hash as a record
    /// spells it; `None` without a policy that reads.
    #[must_use]
    pub fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }

    /// Whether the version in the file is formal, the holds in force
    /// counted, as [`Standing::formal`] counts them: a version a hold keeps
    /// from being formal becomes formal in the commit that releases the
    /// hold. The check against the history reads both sides of a step by
    /// this one rule, so a restart fails one step: the one in which it is
    /// formal.
    #[must_use]
    pub fn file_is_formal(&self) -> bool {
        self.file_is_formal
    }

    /// The version that is formal: the one in the file once it is formal;
    /// until then the versions it could replace, which are the formal
    /// versions no formal version has replaced, and where there is more
    /// than one of those, the candidates a reviewer chooses among
    /// ([`Replaces`]). With no policy that reads, the formal versions no
    /// formal version has replaced. Empty when no version is formal.
    #[must_use]
    pub fn formal(&self) -> &[String] {
        &self.formal
    }

    /// Whether the version `newer` replaced the version `older`, directly
    /// or through other versions. The only order there is between two
    /// versions: nothing compares them by time.
    #[must_use]
    pub fn replaced(&self, older: &str, newer: &str) -> bool {
        self.rests_on
            .iter()
            .any(|(below, above)| below == older && above == newer)
    }
}

impl Standing {
    /// Whether the versions `one` and `other` are formal by their
    /// acceptances and have nothing in common: neither replaced the other,
    /// and no version was replaced by both, directly or through other
    /// versions. So it is between a version accepted again under no policy,
    /// a restart, and the versions that were formal before it; two branches
    /// that each replaced the same version are not apart.
    #[must_use]
    pub fn apart(&self, one: &str, other: &str) -> bool {
        let accepted = |version: &str| self.accepted.iter().any(|name| name == version);
        let below = |version: &str, under: &str| version == under || self.replaced(under, version);
        one != other
            && accepted(one)
            && accepted(other)
            && !self
                .accepted
                .iter()
                .any(|common| below(one, common) && below(other, common))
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

/// What a [`Tree`] is read from: which versions are formal, the roles of
/// each, and which versions each one is formal only through.
type Standings = (Vec<bool>, Roles, Vec<Vec<bool>>);

/// Which of `versions` are formal, with the roles of each: first what
/// would be formal were there no hold — the tree a hold is read in, to say
/// which versions the version it names rests on — and then what is formal
/// under `in_force`, the holds in force.
fn formal_of(
    versions: &[Version],
    parts: &[PartRecord],
    in_force: &[&PartRecord],
) -> (Standings, Standings) {
    let free = vec![false; versions.len()];
    let (without_holds, roles) = fixed_point(versions, parts, &free);
    let needed = needed_by(versions, parts, &free, &without_holds);
    let unheld = Tree {
        versions,
        formal: &without_holds,
        parts,
        roles: &roles,
        needed: &needed,
    };
    let kept_out: Vec<bool> = (0..versions.len())
        .map(|index| {
            in_force.iter().any(|hold| {
                versions[index].has_part_of(hold) && !unheld.stays_under(hold).contains(&index)
            })
        })
        .collect();
    let held = if kept_out.contains(&true) {
        let (formal, roles) = fixed_point(versions, parts, &kept_out);
        let needed = needed_by(versions, parts, &kept_out, &formal);
        (formal, roles, needed)
    } else {
        (without_holds.clone(), roles.clone(), needed.clone())
    };
    ((without_holds, roles, needed), held)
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
/// say, so `v` cannot be the one that replaced it.
///
/// This is what tells the two edges of a circle apart without an order. A
/// later version may take back a part as an earlier version had it, and
/// the acceptance of that part, which names the version being replaced,
/// then reads as the earlier version replacing the later one too. The
/// earlier one is formal without the later, and the later is not without
/// the earlier. Where each of two versions is formal without the other,
/// nothing here says which edge came second, and both are read.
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
/// ([`crate::counting::same_approver`]).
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

/// The versions with which of them are formal: what is read to say which
/// version the one in the file replaces.
struct Tree<'a> {
    /// The version in the file first.
    versions: &'a [Version],
    formal: &'a [bool],
    parts: &'a [PartRecord],
    roles: &'a Roles,
    /// For each version, the versions that are formal only with it
    /// ([`needed_by`]).
    needed: &'a [Vec<bool>],
}

impl Tree<'_> {
    /// Whether the version `index`, a formal one, replaces `replaced`.
    fn replaces_it(&self, index: usize, replaced: Option<usize>) -> bool {
        let replaced = replaced.map(|replaced| &self.versions[replaced]);
        missing(&self.versions[index], replaced, self.parts, self.roles).is_empty()
    }

    /// The versions the version `index` replaces: those its acceptances
    /// name that are formal, or none, and that it lacks nothing to replace.
    /// A version that is formal only with `index` is not one of them: it
    /// rests on `index`, and an acceptance that names it, of a part
    /// `index` has, was given to a later version that took that part
    /// back. Read otherwise, the two would have replaced each other.
    fn replaced_by(&self, index: usize) -> Vec<Option<usize>> {
        replaced_by(&self.versions[index], self.versions, self.parts)
            .into_iter()
            .filter(|replaced| replaced.is_none_or(|replaced| self.formal[replaced]))
            .filter(|replaced| replaced.is_none_or(|replaced| !self.needed[index][replaced]))
            .filter(|replaced| self.replaces_it(index, *replaced))
            .collect()
    }

    /// The versions the version `index` rests on: those it replaces, those
    /// they replace, and so on, each once.
    fn rests_on(&self, index: usize) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        let mut pending = vec![index];
        while let Some(next) = pending.pop() {
            for replaced in self.replaced_by(next).into_iter().flatten() {
                if replaced != index && !found.contains(&replaced) {
                    found.push(replaced);
                    pending.push(replaced);
                }
            }
        }
        found
    }

    /// The versions that stay formal under `hold`, a hold in force on a
    /// part: the version it names, which was formal when it was written,
    /// and the versions that one rests on. None when it names no version,
    /// or one that is not formal.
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

    /// The formal versions no formal version replaces, as indices.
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

    /// The versions every one of `tips` rests on, of which none rests on
    /// another: where two branches parted. None with fewer than two.
    fn common_base(&self, tips: &[usize]) -> Vec<usize> {
        let [first, others @ ..] = tips else {
            return Vec::new();
        };
        if others.is_empty() {
            return Vec::new();
        }
        let mut common = self.rests_on(*first);
        for tip in others {
            let below = self.rests_on(*tip);
            common.retain(|version| below.contains(version));
        }
        let nearest: Vec<usize> = common
            .iter()
            .copied()
            .filter(|version| {
                !common
                    .iter()
                    .any(|other| self.rests_on(*other).contains(version))
            })
            .collect();
        nearest
    }

    /// The versions the version in the file, which is not formal, could
    /// replace, read from the store alone; `None` among them is no version.
    ///
    /// They are the formal versions nothing has replaced; where there is
    /// more than one, the version their branches parted from, which the
    /// version in the file may replace as each of them did; and each other
    /// formal version — or none, for a restart — that an acceptance of one
    /// of its parts names, when none of the first has that part with that
    /// hash. With no formal version at all, it could replace none: it is a
    /// first version. Which of them it was in the parent commit is not
    /// read here: the check against the history holds a record to that.
    ///
    /// Where versions are formal and each has been replaced by another —
    /// versions that replaced each other, each formal without the other,
    /// so that nothing says which came last — every formal version is one
    /// it could replace: the reviewer chooses, and no version is never the
    /// answer while one is formal.
    fn candidates(&self) -> Vec<Option<usize>> {
        let file = &self.versions[0];
        let tips = self.tips();
        let mut candidates: Vec<Option<usize>> = tips.iter().copied().map(Some).collect();
        candidates.extend(self.common_base(&tips).into_iter().map(Some));
        if tips.is_empty() {
            candidates.extend(
                (0..self.versions.len())
                    .filter(|index| self.formal[*index])
                    .map(Some),
            );
        }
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
            let named = match record.policy_version() {
                None => None,
                Some(named) => {
                    let found = self.versions.iter().position(|other| other.hash == named);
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
    }

    /// The version a record written now on a part of the version in the
    /// file names: once that version is formal, itself; until then, the
    /// version it replaces, of those it could. No version is offered beside
    /// a formal one: a restart is asked for, and not fallen into.
    fn replaces(&self) -> Replaces {
        if self.formal[0] {
            return Replaces::Version(self.versions[0].hash);
        }
        let offered: Vec<ViewHash> = self
            .candidates()
            .into_iter()
            .flatten()
            .map(|index| self.versions[index].hash)
            .collect();
        match offered.as_slice() {
            [] => Replaces::None,
            [one] => Replaces::Version(*one),
            _ => Replaces::Open(offered),
        }
    }

    /// What the version in the file, which is not formal, lacks to replace
    /// each version it could ([`Tree::candidates`]).
    fn replacing(&self) -> Vec<Replacing> {
        let file = &self.versions[0];
        self.candidates()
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
        .collect();
    format!("{}: {}", part.part, rules.join("; "))
}

/// One hold in force on a part, as every front end says it.
#[must_use]
pub fn part_hold(hold: &PartHold) -> String {
    format!("{}: on hold by {}: {}", hold.part, hold.by, hold.comment)
}

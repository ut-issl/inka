//! The review of the parts of a policy (`docs/en/design/policy-language.md`
//! → Reviewing the policy, Where): which version the change in the file can
//! be said to replace, and, once that is stated, the parts that changed
//! against it, each with the difference of its canonical forms, what its
//! acceptances lack, the reviewer's own judgement, and what a rule changes.
//!
//! Every front end shows what is computed here: `inka review --policy`
//! prints it, and the page of the Web UI draws it. It is read from the
//! argument, the records and the version stated as replaced, and from
//! nothing else: no history, and no clock.
//!
//! Nothing here chooses the replaced version. [`proposal`] says what the
//! store has to say of it — the versions the acceptances name already, and
//! the formal versions that have not been replaced — and puts one forward
//! only where a single choice follows. Whoever records states it, and
//! [`review`] takes it as stated. A restart, which replaces no version
//! while a version is formal, is never put forward.

use serde::{Deserialize, Serialize};

use crate::argument::Argument;
use crate::counting::Reviewing;
use crate::hash::ViewHash;
use crate::lines::{self, LineDifference};
use crate::record::v2::Label;
use crate::record::v3::PartRecord;
use crate::recording::Replaced;
use crate::records::Records;

use super::accounts::{self, AccountMember, Answer};
use super::canonical::{self, Canonical, CanonicalPart};
use super::effect::{self, EffectError, RuleChange, RuleEffect};
use super::formal::{Formality, MissingPart, NotFormal, PartHold, Standing};

/// A version a change of the policy can be said to replace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", content = "version", rename_all = "snake_case")]
pub enum Choice {
    /// No version: a first version, or a restart.
    NoVersion,
    /// The version of this hash.
    Version(String),
}

impl Choice {
    fn of(version: Option<String>) -> Self {
        version.map_or(Choice::NoVersion, Choice::Version)
    }

    /// The choice as a record on a part states it; `None` when the hash
    /// does not read as one, which no hash given here does.
    #[must_use]
    pub fn replaced(&self) -> Option<Replaced> {
        match self {
            Choice::NoVersion => Some(Replaced::None),
            Choice::Version(version) => version.parse().ok().map(Replaced::Version),
        }
    }
}

/// What the store says of the version the policy in the file replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Proposal {
    /// The hash of the version in the file.
    pub version: String,
    /// Whether the version in the file is formal. Nothing is then replaced:
    /// a record on a part of it names that version itself, and the rest of
    /// this is empty.
    pub formal: bool,
    /// Of the versions the acceptances of its parts name already as the
    /// one replaced ([`NotFormal::replacing`]), in record order, those
    /// that are among `candidates`, and no version when it is named. A
    /// version so named that is not formal is left out: nothing can
    /// replace it, and the evaluation reports it. So is one that has been
    /// replaced: an acceptance of a part that an earlier change brought
    /// names the version that change replaced, and says nothing of this
    /// one.
    pub named: Vec<Choice>,
    /// The formal versions that have not been replaced
    /// ([`Standing::in_force`]): in most stores one.
    pub candidates: Vec<String>,
    /// Whether a version of the policy is formal at all. With none, the
    /// version in the file is a first version; with one, replacing no
    /// version is a restart.
    pub any_formal: bool,
    /// The one choice that follows from the above, when one does: the
    /// version the acceptances name, when they name one only; with none
    /// named, the candidate, when there is one only; and no version, when
    /// no version is formal. A restart is never put forward, also when
    /// acceptances name it already. `None` leaves the choice to whoever
    /// records.
    pub proposed: Option<Choice>,
}

/// What became of a part between the version replaced and the one in the
/// file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PartChange {
    /// The version replaced has no part of this name, or no version is
    /// replaced.
    Added,
    /// The version replaced has a part of this name with another hash.
    Changed,
}

/// One part of the policy in the file that changed against the version
/// replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PartReview {
    /// The part, as a record names it: `role:<name>`, `phases`, `current`,
    /// `list` or `rule:<heading>`.
    pub part: String,
    pub change: PartChange,
    /// The canonical text of the part in the version replaced; `None` when
    /// the part is added.
    pub before: Option<String>,
    /// The canonical text of the part in the file.
    pub after: String,
    /// The two canonical texts compared line by line; an added part against
    /// nothing.
    pub difference: LineDifference,
    /// What the acceptances of the part lack against the version replaced:
    /// the `accept policy` rules of that version they do not meet, or none
    /// when no acceptance is there. `None` when the part has what it
    /// needs.
    pub missing: Option<MissingPart>,
    /// The reviewer's own last judgement on the part as it reads now that
    /// names the version replaced: an accept, a hold or an abstain. `None`
    /// when they have made none, and when no reviewer is given.
    pub own: Option<Label>,
    /// What the part changes on the nodes of the argument. Of a rule, the
    /// effect of that rule. Of the list, the effects of the removed rules,
    /// which have no part of their own in the file. Of `current` — or of
    /// `phases`, when `current` did not change — the effects of the rules
    /// whose text is the same and that ask something else of a node, since
    /// their `when` holds in one version only. Empty for any other part.
    pub effects: Vec<RuleEffect>,
    /// Of a role, who each member written as `id(...)` is, in the order of
    /// the canonical text, which is that of `after` and of the difference
    /// ([`accounts::members_of`]): the names the signed records
    /// carry for the account, held against the name in the comment beside
    /// the member. Empty for any other part. The provider is not asked
    /// here: [`PolicyReview::answered`] takes what it said.
    pub members: Vec<AccountMember>,
}

/// What the provider said of one account it was asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    /// The account's number at GitHub, the one provider that is asked.
    pub number: String,
    /// The name of the account now; `None` when GitHub knows no such
    /// account.
    pub name: Option<String>,
}

/// The review of the parts of the policy in the file, against the version
/// stated as replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PolicyReview {
    /// The hash of the version in the file.
    pub version: String,
    /// Whether the version in the file is formal: no part is then listed.
    pub formal: bool,
    /// The version stated as replaced; `None` when the version in the file
    /// is formal, where nothing is replaced.
    pub replaced: Option<Choice>,
    /// The parts that changed against the version replaced, in canonical
    /// order: every part when no version is replaced.
    pub parts: Vec<PartReview>,
    /// The holds in force on the parts of the version in the file, in
    /// record order ([`Formality::holds`]).
    pub holds: Vec<PartHold>,
    /// The identifiers of those holds the reviewer has abstained on.
    pub abstained: Vec<String>,
    /// What the version in the file lacks to be formal, as the evaluation
    /// reports it; `None` when it is formal.
    pub not_formal: Option<NotFormal>,
}

impl PolicyReview {
    /// The numbers of the GitHub accounts the members of the roles shown
    /// are written as, each once: what a caller that may use the network
    /// asks GitHub the name of ([`accounts::asked_of`]).
    #[must_use]
    pub fn asked(&self) -> Vec<String> {
        accounts::asked_of(self.parts.iter().flat_map(|part| &part.members))
    }

    /// Takes `answers` as what GitHub said of the accounts it was asked
    /// about, and judges each member whose account is among them again.
    pub fn answered(&mut self, answers: &[Answered]) {
        for member in self.parts.iter_mut().flat_map(|part| &mut part.members) {
            if !member.is_asked() {
                continue;
            }
            if let Some(answer) = answers.iter().find(|answer| answer.number == member.number) {
                member.answered(match &answer.name {
                    Some(name) => Answer::Named { name: name.clone() },
                    None => Answer::NoSuchAccount,
                });
            }
        }
    }
}

/// Why the parts of a policy could not be reviewed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReviewError {
    /// The project is of format 2, or names no policy.
    #[error("the project has no policy: a part of the policy is recorded on in format 3 only")]
    NoPolicy,
    /// The version stated as replaced is not a formal version: not stored,
    /// or lacking acceptances, or kept out by a hold.
    #[error(
        "the policy in the file cannot replace {version}: it is not a formal version of the policy"
    )]
    ReplacedVersionNotFormal { version: ViewHash },
    /// What the rules change could not be computed.
    #[error(transparent)]
    Effect(#[from] EffectError),
}

/// What `records` say of the version the policy of `argument` replaces.
///
/// # Errors
///
/// Returns [`ReviewError::NoPolicy`] in a project of format 2 or without a
/// policy.
pub fn proposal(argument: &Argument, records: &Records) -> Result<Proposal, ReviewError> {
    let policy = (argument.policy_canonical.as_ref()).ok_or(ReviewError::NoPolicy)?;
    let formality = Formality::of_canonical(policy, records);
    Ok(proposal_of(policy, records, &formality))
}

fn proposal_of(policy: &Canonical, records: &Records, formality: &Formality) -> Proposal {
    let version = policy.version.to_string();
    let Some(not_formal) = formality.not_formal() else {
        return Proposal {
            version,
            formal: true,
            named: Vec::new(),
            candidates: Vec::new(),
            any_formal: true,
            proposed: None,
        };
    };
    // The text of a policy that loaded reads; were it not to, nothing
    // would be known of the formal versions, and nothing is put forward.
    let standing = Standing::of(Some(&policy.text), records).unwrap_or_default();
    let candidates: Vec<String> = (standing.in_force().into_iter())
        .map(str::to_owned)
        .collect();
    let named: Vec<Choice> = (not_formal.replacing.iter())
        .filter(|replacing| match &replacing.replaces {
            Some(version) => candidates.contains(version),
            None => true,
        })
        .map(|replacing| Choice::of(replacing.replaces.clone()))
        .collect();
    let any_formal = !standing.formal().is_empty();
    let proposed = match (named.as_slice(), candidates.as_slice()) {
        ([Choice::Version(version)], _) => Some(Choice::Version(version.clone())),
        ([], [candidate]) => Some(Choice::Version(candidate.clone())),
        ([] | [Choice::NoVersion], _) if !any_formal => Some(Choice::NoVersion),
        _ => None,
    };
    Proposal {
        version,
        formal: false,
        named,
        candidates,
        any_formal,
        proposed,
    }
}

/// The review of the parts of the policy of `argument`, which replaces the
/// version `replaced` states, as `records` have it, for `reviewer` when one
/// is given. Once the version in the file is formal nothing is replaced,
/// whatever is stated: no part is listed, and the holds in force are.
///
/// # Errors
///
/// Returns [`ReviewError::NoPolicy`] in a project of format 2 or without a
/// policy, [`ReviewError::ReplacedVersionNotFormal`] when the version
/// stated is not a formal version of the store, and
/// [`ReviewError::Effect`] when what the rules change cannot be computed.
pub fn review(
    argument: &Argument,
    records: &Records,
    replaced: Replaced,
    reviewer: Option<Reviewing<'_>>,
) -> Result<PolicyReview, ReviewError> {
    let (Some(policy), Some(canonical)) = (&argument.policy, &argument.policy_canonical) else {
        return Err(ReviewError::NoPolicy);
    };
    let formality = Formality::of_canonical(canonical, records);
    let own = |record: &PartRecord| reviewer.is_some_and(|reviewer| reviewer.owns_part(record));
    let holds = formality.holds().to_vec();
    let abstained = (holds.iter())
        .filter(|hold| {
            records.on_parts().iter().any(|record| {
                own(record)
                    && record.label() == Label::Abstain
                    && record.re().is_some_and(|re| re.to_string() == hold.id)
            })
        })
        .map(|hold| hold.id.clone())
        .collect();
    let mut review = PolicyReview {
        version: canonical.version.to_string(),
        formal: formality.not_formal().is_none(),
        replaced: None,
        parts: Vec::new(),
        holds,
        abstained,
        not_formal: formality.not_formal().cloned(),
    };
    if review.formal {
        return Ok(review);
    }
    let named = match replaced {
        Replaced::None => None,
        Replaced::Version(version) => Some(version),
    };
    let not_formal = |version| ReviewError::ReplacedVersionNotFormal { version };
    let before = match named {
        Some(version) => {
            let stored = effect::stored(records, version).ok_or_else(|| not_formal(version))?;
            Some(canonical::canonical(&stored))
        }
        None => None,
    };
    let missing = match (
        formality.missing_to_replace(canonical, records, named),
        named,
    ) {
        (Some(missing), _) => missing,
        (None, Some(version)) => return Err(not_formal(version)),
        // The canonical text of a policy that loaded reads as one.
        (None, None) => return Err(ReviewError::NoPolicy),
    };
    let effects = effect::of_change(&argument.view, policy, records, named)?;
    review.replaced = Some(Choice::of(named.map(|version| version.to_string())));
    // The members of a role are shown in the order its canonical text has
    // them, under the difference of that text.
    let sorted = canonical::sorted(policy);
    review.parts = changed(canonical, before.as_ref())
        .map(|(part, earlier)| PartReview {
            part: part.name.clone(),
            change: match earlier {
                Some(_) => PartChange::Changed,
                None => PartChange::Added,
            },
            before: earlier.map(|earlier| earlier.text.clone()),
            after: part.text.clone(),
            difference: lines::line_by_line(earlier.map_or("", |part| &part.text), &part.text),
            missing: missing
                .iter()
                .find(|lacks| lacks.part == part.name)
                .cloned(),
            own: own_judgement(part, named, records.on_parts(), own),
            effects: Vec::new(),
            members: (part.name.strip_prefix("role:"))
                .map(|role| accounts::members_of(&sorted, role, records))
                .unwrap_or_default(),
        })
        .collect();
    attach(&mut review.parts, effects);
    Ok(review)
}

/// The parts of `file` that `before`, the version replaced, does not have
/// with the same hash, in canonical order, each with the part of that name
/// `before` has; every part when no version is replaced.
fn changed<'a>(
    file: &'a Canonical,
    before: Option<&'a Canonical>,
) -> impl Iterator<Item = (&'a CanonicalPart, Option<&'a CanonicalPart>)> {
    let parts = move || before.into_iter().flat_map(|before| &before.parts);
    (file.parts.iter())
        .filter(move |part| !parts().any(|other| other == *part))
        .map(move |part| (part, parts().find(|other| other.name == part.name)))
}

/// The last judgement among `records` — an accept, a hold, or an abstain
/// that refers to no hold — that is the reviewer's `own`, on `part` as it
/// reads now, and names `replaced` as the version replaced.
fn own_judgement(
    part: &CanonicalPart,
    replaced: Option<ViewHash>,
    records: &[PartRecord],
    own: impl Fn(&PartRecord) -> bool,
) -> Option<Label> {
    (records.iter().rev())
        .find(|record| {
            own(record)
                && record.re().is_none()
                && matches!(record.label(), Label::Accept | Label::Hold | Label::Abstain)
                && record.view_hash() == part.hash
                && record.policy_version() == replaced
                && record.part().to_string() == part.name
        })
        .map(PartRecord::label)
}

/// Puts each of `effects` under the part of `parts` it is shown with: a
/// rule of the file under its own part, a removed rule under the list, and
/// a rule whose text is the same and that changes a requirement under
/// `current`, or under `phases` when `current` did not change. A rule that
/// is the same and changes nothing is shown nowhere.
fn attach(parts: &mut [PartReview], effects: Vec<RuleEffect>) {
    let moved = if parts.iter().any(|part| part.part == "current") {
        "current"
    } else {
        "phases"
    };
    for effect in effects {
        let under = match effect.change {
            RuleChange::Added | RuleChange::Changed => effect.part.as_str(),
            RuleChange::Removed => "list",
            RuleChange::Same if effect.changed.is_empty() => continue,
            RuleChange::Same => moved,
        };
        if let Some(part) = parts.iter_mut().find(|part| part.part == under) {
            part.effects.push(effect);
        }
    }
}

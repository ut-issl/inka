//! The record on a part of the policy.
//!
//! A record can target a *part* of the policy ([`Part`]) where a record on
//! a node targets a node (`policy-language.md` → Reviewing the policy). It
//! is laid out as the record on a node is — `spec.md` → *Records (v3)*,
//! frozen by the golden vectors under `tests/golden/record/v3/` — with:
//!
//! - `"policy:<part>"` as its target, and the hash of the part as its view
//!   hash;
//! - `side`, `ancestors` and `tags` empty (`null`, `[]`, `[]`);
//! - the labels `accept`, `hold`, `abstain` and `release` only;
//! - `policy_hash` naming the version of the policy the record replaces.
//!
//! A record on a part is a [`PartRecord`]. A line of a store is one, or a
//! record on a node: [`super::Recorded`] reads it.

use std::fmt;
use std::str::FromStr;

use serde::{Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::node::{
    Common, Frontend, Label, RecordError, RecordId, Signature, Signed, Verified,
    canonical_bytes_of, validate_common,
};
use super::{RECORD_VERSION, Timestamp, has_forbidden_control};
use crate::hash::ViewHash;
use crate::identity::{self, Issuers, SignatureError, Signer};

/// The kind of a target that is a part of the policy: `policy:<part>`.
pub const POLICY_KIND: &str = "policy";

/// A part of the policy a record can target (`policy-language.md` →
/// Reviewing the policy): one declaration, or the list of the headings of
/// all of them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    /// The role of that name: `role:<name>`.
    Role(String),
    /// The order of the phases: `phases`.
    Phases,
    /// The current phase: `current`.
    Current,
    /// The headings of all declarations: `list`.
    List,
    /// The rule with that heading, in its canonical text:
    /// `rule:<heading>`.
    Rule(String),
}

/// Displays as the name of the part, `role:<name>`, `phases`, `current`,
/// `list` or `rule:<heading>`: the name
/// [`crate::policy::canonical::CanonicalPart::name`] gives it.
impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Part::Role(name) => write!(f, "role:{name}"),
            Part::Phases => f.write_str("phases"),
            Part::Current => f.write_str("current"),
            Part::List => f.write_str("list"),
            Part::Rule(heading) => write!(f, "rule:{heading}"),
        }
    }
}

impl FromStr for Part {
    type Err = InvalidPart;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidPart(text.to_owned());
        // A name or a heading is one line of text, as the canonical text
        // writes it: no control character, nothing around it.
        let named = |name: &str| {
            !name.is_empty() && name.trim() == name && !has_forbidden_control(name, false)
        };
        match text {
            "phases" => Ok(Part::Phases),
            "current" => Ok(Part::Current),
            "list" => Ok(Part::List),
            _ => {
                if let Some(name) = text.strip_prefix("role:") {
                    let fits = named(name) && !name.contains(char::is_whitespace);
                    return fits
                        .then(|| Part::Role(name.to_owned()))
                        .ok_or_else(invalid);
                }
                if let Some(heading) = text.strip_prefix("rule:") {
                    return named(heading)
                        .then(|| Part::Rule(heading.to_owned()))
                        .ok_or_else(invalid);
                }
                Err(invalid())
            }
        }
    }
}

/// A part that is not `role:<name>`, `phases`, `current`, `list` or
/// `rule:<heading>`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "expected a part of the policy, `role:<name>`, `phases`, `current`, `list` or \
     `rule:<heading>`, found `{0}`"
)]
pub struct InvalidPart(pub String);

/// Everything a record on a part of the policy is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartFields {
    /// The part the record is on.
    pub part: Part,
    /// The hash of the part, in the version of the policy in the file.
    pub view_hash: ViewHash,
    /// An accept, a hold, an abstain or a release.
    pub label: Label,
    pub comment: Option<String>,
    /// The hold on a part a release ends, or an abstain declines to judge.
    pub re: Option<RecordId>,
    pub reviewer: String,
    pub timestamp: Timestamp,
    /// The `current` of the policy when the record is written; `None` when
    /// the policy declares no phases.
    pub phase: Option<String>,
    /// A reviewer-side reservation: a phase this judgement is placed toward.
    pub until: Option<String>,
    /// The hash of the version the record replaces; `None` on the
    /// acceptances of a first version or a restart.
    pub policy_hash: Option<String>,
    pub frontend: Frontend,
    /// `None` for an unsigned record.
    pub signature: Option<Signature>,
}

/// One record on a part of the policy.
///
/// As with [`Record`], the fields are private and every way in validates, so
/// a [`PartRecord`] in hand is a well-formed record on a part. It is written
/// with every key of a record on a node, in the same order, with `side`,
/// `ancestors` and `tags` empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartRecord {
    part: Part,
    view_hash: ViewHash,
    label: Label,
    comment: Option<String>,
    re: Option<RecordId>,
    reviewer: String,
    timestamp: Timestamp,
    phase: Option<String>,
    until: Option<String>,
    policy_hash: Option<String>,
    frontend: Frontend,
    signature: Signed,
    signer: Verified,
}

/// Writes every key of a record, in the order of a record on a node:
/// `side` as `null`, `ancestors` and `tags` as `[]`.
impl Serialize for PartRecord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let signature = self.signature.0.as_ref();
        let none: Option<()> = None;
        let empty: [(); 0] = [];
        let mut map = serializer.serialize_map(Some(18))?;
        map.serialize_entry("v", &RECORD_VERSION)?;
        map.serialize_entry("target", &self.target())?;
        map.serialize_entry("view_hash", &self.view_hash)?;
        map.serialize_entry("side", &none)?;
        map.serialize_entry("label", &self.label)?;
        map.serialize_entry("comment", &self.comment)?;
        map.serialize_entry("re", &self.re)?;
        map.serialize_entry("ancestors", &empty)?;
        map.serialize_entry("tags", &empty)?;
        map.serialize_entry("reviewer", &self.reviewer)?;
        map.serialize_entry("timestamp", &self.timestamp)?;
        map.serialize_entry("phase", &self.phase)?;
        map.serialize_entry("until", &self.until)?;
        map.serialize_entry("policy_hash", &self.policy_hash)?;
        map.serialize_entry("frontend", &self.frontend)?;
        map.serialize_entry("key_id", &signature.map(|s| &s.key_id))?;
        map.serialize_entry("sig", &signature.map(|s| &s.sig))?;
        map.serialize_entry("cert", &signature.map(|s| &s.cert))?;
        map.end()
    }
}

impl PartRecord {
    /// Builds a record on a part from its fields.
    ///
    /// # Errors
    ///
    /// Returns a [`RecordError`] when the fields break a record invariant:
    /// a part whose name a stored line does not read back, a label a part
    /// does not take, a release without `re`, an accept or a hold with one,
    /// a hold or a release without a comment, and the rules every record's
    /// fields are held to.
    pub fn new(fields: PartFields) -> Result<Self, RecordError> {
        let record = Self {
            part: fields.part,
            view_hash: fields.view_hash,
            label: fields.label,
            comment: fields.comment,
            re: fields.re,
            reviewer: fields.reviewer,
            timestamp: fields.timestamp,
            phase: fields.phase,
            until: fields.until,
            policy_hash: fields.policy_hash,
            frontend: fields.frontend,
            signature: Signed(fields.signature),
            signer: Verified::default(),
        };
        record.validate()?;
        Ok(record)
    }

    fn validate(&self) -> Result<(), RecordError> {
        // The part is one its name reads back as: a record built with a
        // name a stored line cannot carry would be written, and then stop
        // the store from loading.
        let name = self.part.to_string();
        if name.parse::<Part>().as_ref() != Ok(&self.part) {
            return Err(InvalidPart(name).into());
        }
        let label = self.label;
        match (label, self.re.is_some()) {
            (Label::Resolved | Label::Dismiss, _) => {
                return Err(RecordError::LabelOnAPart { label });
            }
            (Label::Release, false) => return Err(RecordError::ReleaseWithoutRe),
            (Label::Accept | Label::Hold, true) => {
                return Err(RecordError::UnexpectedRe { label });
            }
            _ => {}
        }
        if matches!(label, Label::Hold | Label::Release) && self.comment.is_none() {
            return Err(RecordError::MissingComment { label });
        }
        validate_common(&Common {
            reviewer: &self.reviewer,
            comment: self.comment.as_deref(),
            phase: self.phase.as_deref(),
            until: self.until.as_deref(),
            policy_hash: self.policy_hash.as_deref(),
            signature: self.signature.0.as_ref(),
        })
    }

    /// The fields the record was built from.
    #[must_use]
    pub fn fields(&self) -> PartFields {
        PartFields {
            part: self.part.clone(),
            view_hash: self.view_hash,
            label: self.label,
            comment: self.comment.clone(),
            re: self.re,
            reviewer: self.reviewer.clone(),
            timestamp: self.timestamp.clone(),
            phase: self.phase.clone(),
            until: self.until.clone(),
            policy_hash: self.policy_hash.clone(),
            frontend: self.frontend,
            signature: self.signature.0.clone(),
        }
    }

    /// The bytes the identifier is the digest of, and a signature is taken
    /// over: as for a record on a node ([`Record::canonical_bytes`]).
    ///
    /// # Panics
    ///
    /// Panics if the record fails to serialize to JSON, which a validated
    /// record cannot do.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        canonical_bytes_of(self)
    }

    /// The record's identifier: the SHA-256 of [`PartRecord::canonical_bytes`].
    #[must_use]
    pub fn id(&self) -> RecordId {
        RecordId::from_digest(Sha256::digest(self.canonical_bytes()).into())
    }

    /// The part the record is on.
    #[must_use]
    pub fn part(&self) -> &Part {
        &self.part
    }

    /// The target as it is written: `policy:<part>`.
    #[must_use]
    pub fn target(&self) -> String {
        format!("{POLICY_KIND}:{}", self.part)
    }

    /// The hash of the part the record was written on.
    #[must_use]
    pub fn view_hash(&self) -> ViewHash {
        self.view_hash
    }

    #[must_use]
    pub fn label(&self) -> Label {
        self.label
    }

    #[must_use]
    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// The hold a release ends, or an abstain declines to judge.
    #[must_use]
    pub fn re(&self) -> Option<RecordId> {
        self.re
    }

    /// Who made the record; also names the storage file.
    #[must_use]
    pub fn reviewer(&self) -> &str {
        &self.reviewer
    }

    #[must_use]
    pub fn timestamp(&self) -> &Timestamp {
        &self.timestamp
    }

    /// The current phase when the record was written, if the policy had
    /// phases.
    #[must_use]
    pub fn phase(&self) -> Option<&str> {
        self.phase.as_deref()
    }

    #[must_use]
    pub fn until(&self) -> Option<&str> {
        self.until.as_deref()
    }

    /// The version the record replaces, as its `sha256:<hex>` spelling.
    #[must_use]
    pub fn policy_hash(&self) -> Option<&str> {
        self.policy_hash.as_deref()
    }

    /// The version the record replaces, as a digest: what a version is
    /// looked up and compared by. The spelling of a record may write its
    /// hex digits in either case, and the record keeps it as it was
    /// signed.
    #[must_use]
    pub fn policy_version(&self) -> Option<ViewHash> {
        self.policy_hash.as_deref()?.parse().ok()
    }

    #[must_use]
    pub fn frontend(&self) -> Frontend {
        self.frontend
    }

    /// The signature fields as they are written, or `None` for an unsigned
    /// record.
    #[must_use]
    pub fn signature(&self) -> Option<&Signature> {
        self.signature.0.as_ref()
    }

    /// Who signed the record, once verified ([`PartRecord::verified`]).
    #[must_use]
    pub fn signer(&self) -> Option<&Signer> {
        self.signer.0.as_ref()
    }

    /// The record with its signature verified against `issuers`, as
    /// [`Record::verified`].
    ///
    /// # Errors
    ///
    /// Returns the [`SignatureError`] that says why a signed record does not
    /// verify.
    pub fn verified(mut self, issuers: &Issuers) -> Result<Self, SignatureError> {
        self.signer = Verified(identity::verify(&self, issuers)?);
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Recorded;

    #[test]
    fn a_part_round_trips_through_its_name() {
        for name in [
            "role:chief",
            "phases",
            "current",
            "list",
            "rule:accept objective * #safety",
        ] {
            let part: Part = name.parse().expect("a part");
            assert_eq!(part.to_string(), name);
        }
    }

    #[test]
    fn rejects_a_name_that_is_no_part() {
        for name in [
            "",
            "role:",
            "role:two words",
            "rule:",
            "rule: padded",
            "rule:a\nb",
            "roles",
            "policy",
        ] {
            assert!(name.parse::<Part>().is_err(), "`{name}` should not parse");
        }
    }

    fn on(part: Part) -> Result<PartRecord, RecordError> {
        PartRecord::new(PartFields {
            part,
            view_hash: "sha256:adabb7fe0fafb8de79f87f76daa1b2e600dfb6a875308a1a83d35f1ea5bc9fda"
                .parse()
                .expect("a hash"),
            label: Label::Accept,
            comment: None,
            re: None,
            reviewer: "erin".to_owned(),
            timestamp: "2026-12-11T10:00:00Z".parse().expect("a timestamp"),
            phase: None,
            until: None,
            policy_hash: None,
            frontend: Frontend::Serve,
            signature: None,
        })
    }

    #[test]
    fn a_record_is_not_built_on_a_part_whose_name_a_stored_line_does_not_read_back() {
        // Arrange: a role and a rule, each with a name that is empty, padded
        // or carries a control character, and a role of two words.
        let names = ["", " chief", "chief ", "chi\u{7}ef", "a\nb"];
        let parts = names
            .iter()
            .flat_map(|name| {
                [
                    Part::Role((*name).to_owned()),
                    Part::Rule((*name).to_owned()),
                ]
            })
            .chain([Part::Role("two words".to_owned())]);

        for part in parts {
            // Act
            let built = on(part.clone());

            // Assert: refused with the name a line would have carried.
            assert_eq!(
                built,
                Err(RecordError::Part(InvalidPart(part.to_string()))),
                "{part:?}"
            );
        }
    }

    #[test]
    fn a_record_built_on_a_part_is_one_its_stored_line_reads_back() {
        for part in [
            Part::Role("chief".to_owned()),
            Part::Phases,
            Part::Current,
            Part::List,
            Part::Rule("accept objective * #safety".to_owned()),
        ] {
            // Arrange
            let record = on(part.clone()).expect("a record on the part");

            // Act
            let line = serde_json::to_string(&record).expect("serializes");
            let read = Recorded::from_line(&line).expect("the line reads");

            // Assert
            assert_eq!(read, Recorded::Part(record), "{part:?}");
        }
    }
}

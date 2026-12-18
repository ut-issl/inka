//! The record v3: what a project of format 3 reads and writes.
//!
//! A record v3 is the record v2 with the differences `spec.md` →
//! *Records (v3)* lists, frozen by the golden vectors under
//! `tests/golden/record/v3/`:
//!
//! - `v` is 3, and a record on a node refers to a hash v3;
//! - the field `approver` is named `reviewer`;
//! - `phase` is `null` in a project without phases;
//! - `policy_hash` names a version of the policy: on a node, the version in
//!   the file when the record was written; on a part, the version it
//!   replaces;
//! - a record can target a *part* of the policy ([`Part`]), as
//!   `"policy:<part>"`, with the hash of the part as its view hash, `side`,
//!   `ancestors` and `tags` empty (`null`, `[]`, `[]`), and the labels
//!   `accept`, `hold`, `abstain` and `release` only.
//!
//! A record v3 on a node says what a record v2 says of a node, and is held
//! in the same type, [`Record`], so everything that reads the records on
//! nodes reads both layouts alike; the type knows which layout it is written
//! in. A record on a part is a [`PartRecord`]. A line of a store of format 3
//! is either: [`Recorded`] reads one.
//!
//! A project of format 3 reads no record v2: a line of another version is
//! refused by its version, before any of its fields is read.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::v2::{
    Common, Frontend, Keys, Label, ReadError, Record, RecordError, RecordId, Signature, Signed,
    Verified, canonical_bytes_of, validate_common,
};
use super::{Target, Timestamp, has_forbidden_control};
use crate::graph::Side;
use crate::hash::ViewHash;
use crate::identity::{self, Issuers, SignatureError, Signer};

/// The record layout version this module writes and reads.
pub const RECORD_VERSION: u64 = 3;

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

/// Everything a record v3 on a node is built from: the fields of a record
/// v2 ([`super::v2::RecordFields`]), with `reviewer` for `approver` and a
/// `phase` that may be `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeFields {
    /// Where the record is addressed.
    pub target: Target,
    /// The hash v3 of the local view of the node.
    pub view_hash: ViewHash,
    /// The side of the target when the record is written.
    pub side: Side,
    pub label: Label,
    pub comment: Option<String>,
    /// The hold a release ends, or the hold an abstain declines to judge.
    pub re: Option<RecordId>,
    /// The edges above the target: `[lister, listed]` id pairs, from the
    /// nodes that list the target up to the roots.
    pub ancestors: Vec<[String; 2]>,
    /// The tags the target carries, without their `#`.
    pub tags: Vec<String>,
    pub reviewer: String,
    pub timestamp: Timestamp,
    /// The `current` of the policy when the record is written; `None` in a
    /// project without phases.
    pub phase: Option<String>,
    /// A reviewer-side reservation: a phase this judgement is placed toward.
    pub until: Option<String>,
    /// The hash of the version of the policy in the file when the record is
    /// written; `None` in a project without a policy.
    pub policy_hash: Option<String>,
    pub frontend: Frontend,
    /// `None` for an unsigned record.
    pub signature: Option<Signature>,
}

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

/// One record v3 on a part of the policy.
///
/// As with [`Record`], the fields are private and every way in validates, so
/// a [`PartRecord`] in hand is a well-formed record on a part. It is written
/// with every key of a record v3, in the same order, with `side`,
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

/// Writes every key of a record v3, in the order of a record on a node:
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
            approver: &self.reviewer,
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

/// One line of a store of format 3: a record v3 on a node or on a part. A
/// store of format 2 holds records on nodes only, which are read as
/// [`Recorded::Node`] where the two are read alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    Node(Record),
    Part(PartRecord),
}

impl Serialize for Recorded {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Recorded::Node(record) => record.serialize(serializer),
            Recorded::Part(record) => record.serialize(serializer),
        }
    }
}

/// Reads one line a session wrote on a node, in the layout the line names:
/// a record v2, or a record v3 on a node. What a page drafts, and a key
/// signs afterwards, is read here whichever format its project is of;
/// `None` for a record v3 on a part of the policy, which no page writes.
///
/// Which of the two a store holds is its project's to say: a store is read
/// through [`crate::records`], which holds every line to the format.
///
/// # Errors
///
/// As [`Record::from_line`] for a line that does not name version 3, and as
/// [`Recorded::from_line`] for one that does.
pub fn node_from_line(line: &str) -> Result<Option<Record>, ReadError> {
    let Keys(keys) = serde_json::from_str(line).map_err(ReadError::Json)?;
    if keys.get("v").and_then(serde_json::Value::as_u64) != Some(RECORD_VERSION) {
        return Record::from_line(line).map(Some);
    }
    Ok(
        match Recorded::from_value(serde_json::Value::Object(keys))? {
            Recorded::Node(record) => Some(record),
            Recorded::Part(_) => None,
        },
    )
}

impl Recorded {
    /// Reads one stored line.
    ///
    /// The version is read first, on its own: a line of another version —
    /// a record v2 among them — says so, instead of failing on the first
    /// field this layout does not know.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError::Json`] when the line is not the JSON object of a
    /// record v3 — a missing or unknown key included — and
    /// [`ReadError::Record`] when it is one that breaks an invariant, a
    /// version other than 3 among them.
    pub fn from_line(line: &str) -> Result<Self, ReadError> {
        let Keys(keys) = serde_json::from_str(line).map_err(ReadError::Json)?;
        Self::from_value(serde_json::Value::Object(keys))
    }

    /// Reads a record v3 from its JSON object, as [`Recorded::from_line`].
    ///
    /// # Errors
    ///
    /// As [`Recorded::from_line`].
    pub fn from_value(value: serde_json::Value) -> Result<Self, ReadError> {
        let version = value.get("v").and_then(serde_json::Value::as_u64);
        if let Some(found) = version
            && found != RECORD_VERSION
        {
            return Err(RecordError::NotOfFormat3 { found }.into());
        }
        let raw: RawRecord = serde_json::from_value(value).map_err(ReadError::Json)?;
        Ok(Self::try_from(raw)?)
    }

    /// The record's identifier.
    #[must_use]
    pub fn id(&self) -> RecordId {
        match self {
            Recorded::Node(record) => record.id(),
            Recorded::Part(record) => record.id(),
        }
    }

    /// The target as it is written: `<kind>:<id>` on a node,
    /// `policy:<part>` on a part.
    #[must_use]
    pub fn target(&self) -> String {
        match self {
            Recorded::Node(record) => record.target().to_string(),
            Recorded::Part(record) => record.target(),
        }
    }

    #[must_use]
    pub fn label(&self) -> Label {
        match self {
            Recorded::Node(record) => record.label(),
            Recorded::Part(record) => record.label(),
        }
    }

    #[must_use]
    pub fn timestamp(&self) -> &Timestamp {
        match self {
            Recorded::Node(record) => record.timestamp(),
            Recorded::Part(record) => record.timestamp(),
        }
    }

    /// Who made the record; also names the storage file.
    #[must_use]
    pub fn reviewer(&self) -> &str {
        match self {
            Recorded::Node(record) => record.approver(),
            Recorded::Part(record) => record.reviewer(),
        }
    }

    /// The signature fields as they are written, or `None` for an unsigned
    /// record.
    #[must_use]
    pub fn signature(&self) -> Option<&Signature> {
        match self {
            Recorded::Node(record) => record.signature(),
            Recorded::Part(record) => record.signature(),
        }
    }

    /// The record with its signature verified against `issuers`.
    ///
    /// # Errors
    ///
    /// Returns the [`SignatureError`] that says why a signed record does not
    /// verify.
    pub fn verified(self, issuers: &Issuers) -> Result<Self, SignatureError> {
        Ok(match self {
            Recorded::Node(record) => Recorded::Node(record.verified(issuers)?),
            Recorded::Part(record) => Recorded::Part(record.verified(issuers)?),
        })
    }
}

/// The raw shape a stored line of a record v3 deserializes to before
/// validation. No key this layout does not know may be there; a key whose
/// value may be `null` may be left out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRecord {
    v: u64,
    target: String,
    view_hash: String,
    side: Option<Side>,
    label: Label,
    comment: Option<String>,
    re: Option<String>,
    ancestors: Vec<[String; 2]>,
    tags: Vec<String>,
    reviewer: String,
    timestamp: String,
    phase: Option<String>,
    until: Option<String>,
    policy_hash: Option<String>,
    frontend: Frontend,
    key_id: Option<String>,
    sig: Option<String>,
    cert: Option<String>,
}

impl TryFrom<RawRecord> for Recorded {
    type Error = RecordError;

    fn try_from(raw: RawRecord) -> Result<Self, Self::Error> {
        if raw.v != RECORD_VERSION {
            return Err(RecordError::NotOfFormat3 { found: raw.v });
        }
        // Signed or not is one fact, said by three fields together.
        let signature = match (raw.key_id, raw.sig, raw.cert) {
            (Some(key_id), Some(sig), Some(cert)) => Some(Signature { key_id, sig, cert }),
            (None, None, None) => None,
            _ => return Err(RecordError::PartialSignature),
        };
        let view_hash = raw.view_hash.parse()?;
        let re = raw.re.as_deref().map(str::parse).transpose()?;
        let timestamp = raw.timestamp.parse()?;
        if let Some(part) = raw
            .target
            .strip_prefix(POLICY_KIND)
            .and_then(|rest| rest.strip_prefix(':'))
        {
            if raw.side.is_some() {
                return Err(RecordError::NodeFieldOnAPart { field: "side" });
            }
            if !raw.ancestors.is_empty() {
                return Err(RecordError::NodeFieldOnAPart { field: "ancestors" });
            }
            if !raw.tags.is_empty() {
                return Err(RecordError::NodeFieldOnAPart { field: "tags" });
            }
            return Ok(Recorded::Part(PartRecord::new(PartFields {
                part: part.parse()?,
                view_hash,
                label: raw.label,
                comment: raw.comment,
                re,
                reviewer: raw.reviewer,
                timestamp,
                phase: raw.phase,
                until: raw.until,
                policy_hash: raw.policy_hash,
                frontend: raw.frontend,
                signature,
            })?));
        }
        Ok(Recorded::Node(Record::new_v3(NodeFields {
            target: raw.target.parse()?,
            view_hash,
            side: raw.side.ok_or(RecordError::NoSide)?,
            label: raw.label,
            comment: raw.comment,
            re,
            ancestors: raw.ancestors,
            tags: raw.tags,
            reviewer: raw.reviewer,
            timestamp,
            phase: raw.phase,
            until: raw.until,
            policy_hash: raw.policy_hash,
            frontend: raw.frontend,
            signature,
        })?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

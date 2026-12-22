//! The record on a node: the type every part of inka reads the records on
//! nodes through.
//!
//! What is here is the record on a node, and what a record on a part of the
//! policy ([`super::part`]) shares with it: the labels, the front ends, the
//! identifier, the signature and the errors.
//!
//! A record states one of six things about a node as its local view was
//! when the record was written. Four are judgements: `accept` and `resolved`
//! agree to the shape of the argument in the local view — `accept` on a node
//! of the pro side, `resolved` on one of the con side — `hold` refuses
//! that agreement on either side, and `abstain` states no judgement. The
//! fifth, `release`, ends the hold its `re` names, and the sixth, `dismiss`,
//! sets aside a counterclaim whose evidence cannot be gathered.
//!
//! A record says where the node stood — its `side`, the edges above it
//! (`ancestors`) and its `tags` — which front end it was made in, and, when
//! it is signed, by which key. Signing and verifying are not done here but
//! in [`crate::identity`]: the three fields of a signature are read and
//! written as they are, and a record this module builds from fields without
//! a signature is unsigned. A signed record carries who signed it only once
//! it has been verified ([`Record::verified`]), as every record loaded from
//! a store has.
//!
//! A reviewer may be named by an email address: see [`approver_name`] for
//! what a name may be.
//!
//! The struct's fields are private and every way in validates, so a
//! [`Record`] in hand is a well-formed record. What "well-formed" means is
//! `spec.md` → *Records (v3)*, frozen by the golden vectors under
//! `tests/golden/record/v3/`.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::{
    InvalidTarget, InvalidTimestamp, Target, Timestamp, has_forbidden_control, is_reference,
    is_windows_reserved,
};
use super::{RECORD_VERSION, Recorded, part};
use crate::graph::Side;
use crate::hash::{InvalidDigest, ViewHash};
use crate::identity::{self, Issuers, SignatureError, Signer};
use crate::lexer::is_tag_name;

/// What a record states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Label {
    /// On a node of the pro side: the claim follows from its supporters
    /// taken together.
    Accept,
    /// On a node of the con side: every ground listed is one the
    /// counterclaim cannot do without, and every answer listed, once
    /// established, answers it.
    Resolved,
    /// Refuses the agreement, on either side; says why.
    Hold,
    /// States no judgement: on the node, or with `re` on a hold.
    Abstain,
    /// States no judgement: ends the hold `re` names, and says why.
    Release,
    /// On a bind of the con side whose evidence is not imported: the
    /// evidence cannot be gathered, so the counterclaim is set aside, and
    /// says why. It counts as a resolved does, on that text only: once the
    /// evidence is imported the bind's text is another, and the test result
    /// decides.
    Dismiss,
}

impl Label {
    /// The label's one spelling where it is written down.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Label::Accept => "accept",
            Label::Resolved => "resolved",
            Label::Hold => "hold",
            Label::Abstain => "abstain",
            Label::Release => "release",
            Label::Dismiss => "dismiss",
        }
    }

    /// The label an acceptance takes on a node of `side`: an accept on the
    /// pro side, a resolved on the con side.
    #[must_use]
    pub const fn acceptance_on(side: Side) -> Self {
        match side {
            Side::Pro => Label::Accept,
            Side::Con => Label::Resolved,
        }
    }
}

/// The front end a record was made in. They are ordered as they are listed
/// here, which is the order a list of judges gives them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum Frontend {
    /// The Web UI opened directly in a browser.
    Browser,
    /// The Web UI served by `inka serve`.
    Serve,
    /// `inka review` in its interactive mode.
    Review,
    /// `inka review` run with its decision on the command line: the one in
    /// which a record can be made without a person looking at a page.
    ReviewArgs,
}

impl Frontend {
    /// The front end's one spelling where it is written down.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Frontend::Browser => "browser",
            Frontend::Serve => "serve",
            Frontend::Review => "review",
            Frontend::ReviewArgs => "review-args",
        }
    }
}

/// The identifier of a record: the SHA-256 of its canonical bytes.
///
/// It is what `re` names a hold by, and what makes two lines one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecordId([u8; 32]);

impl RecordId {
    /// The identifier that is the digest `digest`.
    pub(super) fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    /// The raw digest.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Displays as `sha256:<hex>`, the spelling `re` stores.
impl fmt::Display for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sha256:")?;
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for RecordId {
    type Err = InvalidDigest;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // The spelling of every digest this system writes down; the view
        // hash's reader is the one place it is parsed.
        text.parse::<ViewHash>()
            .map(|digest| Self(*digest.as_bytes()))
    }
}

impl Serialize for RecordId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// The three fields a signed record carries and an unsigned one leaves
/// `null`. They are kept as written: nothing here checks that `sig` is a
/// signature of the record, or that `cert` certifies `key_id`; that is
/// [`crate::identity::verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// The fingerprint of the signing key, `SHA256:<base64>`.
    pub key_id: String,
    /// The sshsig blob over the record's canonical bytes, in base64 on one
    /// line.
    pub sig: String,
    /// The certificate of the signing key, as an OpenSSH public-key line
    /// without a comment.
    pub cert: String,
}

/// The signature fields of a record as they are stored: the three keys of a
/// [`Signature`], all `null` on an unsigned record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Signed(pub(super) Option<Signature>);

impl Serialize for Signed {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let signature = self.0.as_ref();
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("key_id", &signature.map(|s| &s.key_id))?;
        map.serialize_entry("sig", &signature.map(|s| &s.sig))?;
        map.serialize_entry("cert", &signature.map(|s| &s.cert))?;
        map.end()
    }
}

/// Who signed a record, once its signature has been verified; nothing for
/// an unsigned record or one not verified.
///
/// Not part of what a record is: it follows from the fields, so two records
/// with the same fields are equal whether either has been verified or not.
#[derive(Debug, Clone, Default)]
pub(super) struct Verified(pub(super) Option<Signer>);

impl PartialEq for Verified {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Verified {}

/// Everything a record on a node is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeFields {
    /// Where the record is addressed.
    pub target: Target,
    /// The hash of the local view of the node.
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

/// One record on a node. See the module docs for what the type guarantees.
///
/// Every part of inka that reads the records on nodes reads them through
/// this one type.
///
/// Field order is the storage order, the one `spec.md` lists the fields in.
/// The canonical bytes sort keys instead: see [`Record::canonical_bytes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    target: Target,
    view_hash: ViewHash,
    side: Side,
    label: Label,
    comment: Option<String>,
    re: Option<RecordId>,
    ancestors: Vec<[String; 2]>,
    tags: Vec<String>,
    /// Written as `reviewer`.
    approver: String,
    timestamp: Timestamp,
    /// `null` in a project without phases.
    phase: Option<String>,
    until: Option<String>,
    policy_hash: Option<String>,
    frontend: Frontend,
    signature: Signed,
    signer: Verified,
}

/// Writes the keys of a record in the storage order.
impl Serialize for Record {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let signature = self.signature.0.as_ref();
        let mut map = serializer.serialize_map(Some(18))?;
        map.serialize_entry("v", &RECORD_VERSION)?;
        map.serialize_entry("target", &self.target)?;
        map.serialize_entry("view_hash", &self.view_hash)?;
        map.serialize_entry("side", &self.side)?;
        map.serialize_entry("label", &self.label)?;
        map.serialize_entry("comment", &self.comment)?;
        map.serialize_entry("re", &self.re)?;
        map.serialize_entry("ancestors", &self.ancestors)?;
        map.serialize_entry("tags", &self.tags)?;
        map.serialize_entry("reviewer", &self.approver)?;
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

impl Record {
    /// Builds a record on a node from its fields.
    ///
    /// # Errors
    ///
    /// Returns a [`RecordError`] when the fields break a record invariant;
    /// see [`RecordError`] for the list.
    pub fn new(fields: NodeFields) -> Result<Self, RecordError> {
        let record = Self {
            target: fields.target,
            view_hash: fields.view_hash,
            side: fields.side,
            label: fields.label,
            comment: fields.comment,
            re: fields.re,
            ancestors: fields.ancestors,
            tags: fields.tags,
            approver: fields.reviewer,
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

    /// The fields of the record: [`Record::new`] of them gives the record
    /// back. With the signature left out, they are what a key signs to make
    /// the signed record of the same judgement.
    #[must_use]
    pub fn fields(&self) -> NodeFields {
        NodeFields {
            target: self.target.clone(),
            view_hash: self.view_hash,
            side: self.side,
            label: self.label,
            comment: self.comment.clone(),
            re: self.re,
            ancestors: self.ancestors.clone(),
            tags: self.tags.clone(),
            reviewer: self.approver.clone(),
            timestamp: self.timestamp.clone(),
            phase: self.phase.clone(),
            until: self.until.clone(),
            policy_hash: self.policy_hash.clone(),
            frontend: self.frontend,
            signature: self.signature.0.clone(),
        }
    }

    /// The record of the same fields with `signature` in place of its own:
    /// what a key that signs the record makes of it.
    ///
    /// # Errors
    ///
    /// As [`Record::new`].
    pub fn with_signature(&self, signature: Option<Signature>) -> Result<Self, RecordError> {
        let record = Self {
            signature: Signed(signature),
            signer: Verified::default(),
            ..self.clone()
        };
        record.validate()?;
        Ok(record)
    }

    /// The record as it reads once the key `signer`'s certificate certifies
    /// has signed it: what the rules of a policy are asked about for a
    /// draft under a certificate alone ([`crate::identity::Device::sign`]),
    /// which is no one's until then. Nothing here verifies; it is for
    /// asking, and what is written is the draft.
    #[must_use]
    pub(crate) fn as_signed_by(&self, signer: &Signer) -> Self {
        Self {
            signer: Verified(Some(signer.clone())),
            ..self.clone()
        }
    }

    /// The one place every record invariant is spelled: construction and
    /// deserialization both end here.
    fn validate(&self) -> Result<(), RecordError> {
        self.validate_label()?;
        validate_common(&Common {
            approver: &self.approver,
            comment: self.comment.as_deref(),
            phase: self.phase.as_deref(),
            until: self.until.as_deref(),
            policy_hash: self.policy_hash.as_deref(),
            signature: self.signature.0.as_ref(),
        })?;
        // A tag as the argument may write one, which is not an identifier:
        // it may start with a digit or a `-`.
        if let Some(tag) = self.tags.iter().find(|tag| !is_tag_name(tag)) {
            return Err(RecordError::InvalidTag(tag.clone()));
        }
        if let Some(id) = self.ancestors.iter().flatten().find(|id| !is_reference(id)) {
            return Err(RecordError::InvalidAncestor(id.clone()));
        }
        Ok(())
    }

    /// What each label requires of `side`, `re` and `comment`.
    fn validate_label(&self) -> Result<(), RecordError> {
        let label = self.label;
        match (label, self.side) {
            (Label::Accept, Side::Con) | (Label::Resolved | Label::Dismiss, Side::Pro) => {
                return Err(RecordError::LabelOnWrongSide {
                    label,
                    side: self.side,
                });
            }
            _ => {}
        }
        match (label, self.re.is_some()) {
            (Label::Release, false) => return Err(RecordError::ReleaseWithoutRe),
            (Label::Accept | Label::Resolved | Label::Hold | Label::Dismiss, true) => {
                return Err(RecordError::UnexpectedRe { label });
            }
            _ => {}
        }
        if matches!(label, Label::Hold | Label::Release | Label::Dismiss) && self.comment.is_none()
        {
            return Err(RecordError::MissingComment { label });
        }
        Ok(())
    }

    /// The bytes the identifier is the digest of, and a signature is taken
    /// over: the sorted-key compact JSON of the record without `sig` and
    /// `cert`, absent optional fields as `null`.
    ///
    /// Sorting is done here rather than left to the JSON library's map order,
    /// so a feature flag elsewhere in a build can never reorder them. The
    /// result is frozen by the golden vectors.
    ///
    /// # Panics
    ///
    /// Panics if the record fails to serialize to JSON, which a validated
    /// record cannot do.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        canonical_bytes_of(self)
    }

    /// The record's identifier: the SHA-256 of [`Record::canonical_bytes`],
    /// the same whether the record is signed or not, and whichever
    /// certificate it carries.
    #[must_use]
    pub fn id(&self) -> RecordId {
        RecordId(Sha256::digest(self.canonical_bytes()).into())
    }

    /// Where the record is addressed: the node as it was named when the
    /// record was written.
    #[must_use]
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// The local view the record refers to.
    #[must_use]
    pub fn view_hash(&self) -> ViewHash {
        self.view_hash
    }

    /// The side the target was on when the record was written.
    #[must_use]
    pub fn side(&self) -> Side {
        self.side
    }

    #[must_use]
    pub fn label(&self) -> Label {
        self.label
    }

    /// Present on every hold and release; optional otherwise.
    #[must_use]
    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// The hold a release ends, or the hold an abstain declines to judge.
    #[must_use]
    pub fn re(&self) -> Option<RecordId> {
        self.re
    }

    /// The edges above the target when the record was written.
    #[must_use]
    pub fn ancestors(&self) -> &[[String; 2]] {
        &self.ancestors
    }

    /// The tags the target carried when the record was written.
    #[must_use]
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// Who made the record; also names the storage file: the `reviewer` of
    /// the record.
    #[must_use]
    pub fn approver(&self) -> &str {
        &self.approver
    }

    #[must_use]
    pub fn timestamp(&self) -> &Timestamp {
        &self.timestamp
    }

    /// The current phase when the record was written: `None` in a project
    /// without phases.
    #[must_use]
    pub fn phase(&self) -> Option<&str> {
        self.phase.as_deref()
    }

    /// The approver-side reservation, if one was placed.
    #[must_use]
    pub fn until(&self) -> Option<&str> {
        self.until.as_deref()
    }

    /// The policy digest, kept as its `sha256:<hex>` spelling.
    #[must_use]
    pub fn policy_hash(&self) -> Option<&str> {
        self.policy_hash.as_deref()
    }

    /// The version of the policy `policy_hash` names, as a digest: what a
    /// version is looked up and compared by. The spelling of a record may
    /// write its hex digits in either case, and the record keeps it as it
    /// was signed.
    #[must_use]
    pub fn policy_version(&self) -> Option<ViewHash> {
        self.policy_hash.as_deref()?.parse().ok()
    }

    /// The front end the record was made in.
    #[must_use]
    pub fn frontend(&self) -> Frontend {
        self.frontend
    }

    /// The signature fields as they are written, or `None` for an unsigned
    /// record. Whether they verify is [`Record::signer`].
    #[must_use]
    pub fn signature(&self) -> Option<&Signature> {
        self.signature.0.as_ref()
    }

    /// Who signed the record, read from its verified certificate: `None` for
    /// an unsigned record, and for a signed one that has not been verified
    /// ([`Record::verified`]). Every record loaded from a store is verified.
    #[must_use]
    pub fn signer(&self) -> Option<&Signer> {
        self.signer.0.as_ref()
    }

    /// The record with its signature verified against `issuers`, the issuer
    /// keys trusted: a signed record then carries who signed it
    /// ([`Record::signer`]). An unsigned record is returned as it is.
    ///
    /// Reads no clock and makes no request: see [`crate::identity::verify`].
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

/// Why a name cannot be the reviewer of a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ApproverNameError {
    #[error("it is empty")]
    Empty,
    #[error(
        "it contains `{}`; a name is ASCII letters and digits and `.`, `_`, `-`, `+`, `@`",
        .0.escape_default()
    )]
    Character(char),
    #[error("it starts with `.`, as a hidden file and the store's own working files do")]
    LeadingDot,
    #[error("it ends with `.`, which Windows drops from a file name")]
    TrailingDot,
    #[error("it is the name of a device on Windows, with or without what follows the first `.`")]
    Device,
}

/// Checks that `name` can be the reviewer of a record.
///
/// An approver names the file its records are kept in,
/// `records/<name>.jsonl`, so a name is held to an allow-list a file name
/// tolerates on Linux, macOS and Windows alike — rather than to a list of
/// characters known to be bad — and wide enough for an email address, which
/// is the approver of a person who logs in with one: ASCII letters, digits,
/// and `.`, `_`, `-`, `+`, `@`. That leaves out every path separator, all
/// whitespace, every control character, and everything Windows forbids in a
/// file name. A name may not start with `.`, which rules out `.` and `..`
/// too, nor end with one, nor be a Windows device name such as `CON` or
/// `NUL`, with or without an extension.
///
/// A name is kept as it was entered, in the record and wherever it is shown,
/// and two names that differ only in the case of their letters are the same
/// approver: see [`same_name`].
///
/// # Errors
///
/// Returns the [`ApproverNameError`] that says which rule the name breaks.
pub fn approver_name(name: &str) -> Result<(), ApproverNameError> {
    if name.is_empty() {
        return Err(ApproverNameError::Empty);
    }
    if let Some(other) = name
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '@')))
    {
        return Err(ApproverNameError::Character(other));
    }
    if name.starts_with('.') {
        return Err(ApproverNameError::LeadingDot);
    }
    if name.ends_with('.') {
        return Err(ApproverNameError::TrailingDot);
    }
    if is_windows_reserved(name) {
        return Err(ApproverNameError::Device);
    }
    Ok(())
}

/// Whether two reviewer names of records are the name of one approver:
/// they are equal, the case of ASCII letters apart. `Alice@Example.com` and
/// `alice@example.com` are one approver, as they are one mailbox and, on a
/// file system that does not tell case apart, one file.
///
/// The one place two such names are compared. Nothing is folded when a name
/// is stored: a record keeps its approver as entered, and its identifier
/// covers the name as written.
#[must_use]
pub fn same_name(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}

/// The keys of a record with their values, as a deserializer gives them: no
/// key twice. Held whole, so the version can be read before the fields.
pub(super) struct Keys(pub(super) serde_json::Map<String, serde_json::Value>);

impl<'de> Deserialize<'de> for Keys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Keys;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("the JSON object of a record")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Keys, A::Error> {
                let mut keys = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if keys.contains_key(&key) {
                        return Err(serde::de::Error::custom(format_args!(
                            "duplicate field `{key}`"
                        )));
                    }
                    let value = map.next_value()?;
                    keys.insert(key, value);
                }
                Ok(Keys(keys))
            }
        }

        deserializer.deserialize_map(Visitor)
    }
}

/// A record on a node read from its keys: its version on its own, and its
/// fields only when the version is 3. A record of another version then says
/// so — a record v2 with how to move the project — instead of failing on
/// the first field this layout does not know. One without a version that
/// can be read is left to the fields to refuse.
fn from_keys(Keys(keys): Keys) -> Result<Record, ReadError> {
    match Recorded::from_value(serde_json::Value::Object(keys))? {
        Recorded::Node(record) => Ok(record),
        Recorded::Part(record) => Err(RecordError::OnAPart {
            target: record.target(),
        }
        .into()),
    }
}

impl<'de> Deserialize<'de> for Record {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Held as its keys, so the version can be read before the fields: a
        // deserializer gives its input once. A key given twice is refused
        // here as it is in a stored line.
        let keys = Keys::deserialize(deserializer)?;
        from_keys(keys).map_err(serde::de::Error::custom)
    }
}

/// Why a stored line is not a record.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error(transparent)]
    Json(serde_json::Error),
    #[error(transparent)]
    Record(#[from] RecordError),
}

/// The version a record v2 names: what a line is recognised as one by, to be
/// told how to move the project. Nothing else of the record v2 is read.
const RECORD_V2: u64 = 2;

/// What a record of the version `found`, which is not 3, is told.
fn of_another_version(found: u64) -> String {
    if found == RECORD_V2 {
        crate::manifest::RECORD_V2_MOVED.to_owned()
    } else {
        format!("record version {found} is not read: this inka reads the record v3")
    }
}

/// A record that breaks an invariant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    #[error(transparent)]
    Target(#[from] InvalidTarget),
    #[error(transparent)]
    Digest(#[from] InvalidDigest),
    #[error(transparent)]
    Timestamp(#[from] InvalidTimestamp),
    #[error(
        "`{}` is recorded on the {} side: an accept is on the pro side and a resolved on the \
         con side", .label.name(), .side.name()
    )]
    LabelOnWrongSide { label: Label, side: Side },
    #[error("a release ends the hold it refers to; `re` is required")]
    ReleaseWithoutRe,
    #[error("`re` refers to a hold from a release or an abstain; a `{}` has none", .label.name())]
    UnexpectedRe { label: Label },
    #[error("a `{}` must say why; `comment` is required", .label.name())]
    MissingComment { label: Label },
    #[error("{field} must not be blank")]
    Blank { field: &'static str },
    #[error("reviewer `{name}` cannot name a record file: {reason}")]
    InvalidApprover {
        name: String,
        reason: ApproverNameError,
    },
    #[error("{field} must not contain control characters")]
    ControlCharacters { field: &'static str },
    #[error("`{0}` is not a tag")]
    InvalidTag(String),
    #[error("`{0}` in `ancestors` is not a block id")]
    InvalidAncestor(String),
    #[error(
        "`key_id`, `sig` and `cert` are all present on a signed record and all `null` on an unsigned one"
    )]
    PartialSignature,
    /// A record of another version than 3: a record v2 is told how to move
    /// ([`crate::manifest::RECORD_V2_MOVED`]).
    #[error("{}", of_another_version(*found))]
    AnotherVersion { found: u64 },
    /// A record on a part of the policy where a record on a node is read.
    #[error("`{target}` is a part of the policy, not a node")]
    OnAPart { target: String },
    /// A record on a part with a label a part does not take.
    #[error(
        "a part of the policy takes an accept, a hold, an abstain or a release, not a `{}`",
        .label.name()
    )]
    LabelOnAPart { label: Label },
    /// A record on a part that says where a node stands.
    #[error("a record on a part of the policy has `{field}` empty")]
    NodeFieldOnAPart { field: &'static str },
    /// A record on a node without the side of the node.
    #[error("a record on a node states its side")]
    NoSide,
    #[error(transparent)]
    Part(#[from] part::InvalidPart),
}

/// The fields every record holds to the same rules, on a node or on a part.
pub(super) struct Common<'a> {
    pub(super) approver: &'a str,
    pub(super) comment: Option<&'a str>,
    pub(super) phase: Option<&'a str>,
    pub(super) until: Option<&'a str>,
    pub(super) policy_hash: Option<&'a str>,
    pub(super) signature: Option<&'a Signature>,
}

/// Holds the fields of [`Common`] to their rules: a name that can name a
/// record file, no blank optional field, no control character but the line
/// breaks of a comment, a comment on a hold and a release, and a
/// `policy_hash` spelled as a digest.
pub(super) fn validate_common(common: &Common<'_>) -> Result<(), RecordError> {
    if let Err(reason) = approver_name(common.approver) {
        return Err(RecordError::InvalidApprover {
            name: common.approver.to_owned(),
            reason,
        });
    }
    let key_id = common.signature.map(|s| s.key_id.as_str());
    let sig = common.signature.map(|s| s.sig.as_str());
    let cert = common.signature.map(|s| s.cert.as_str());
    let optional = [
        ("phase", common.phase),
        ("comment", common.comment),
        ("until", common.until),
        ("key_id", key_id),
        ("sig", sig),
        ("cert", cert),
    ];
    for (field, value) in optional {
        if value.is_some_and(|value| value.trim().is_empty()) {
            return Err(RecordError::Blank { field });
        }
    }
    // A comment is prose and may break lines; a single-valued field may
    // not carry any control character at all.
    let single_valued = [
        ("phase", common.phase),
        ("until", common.until),
        ("key_id", key_id),
        ("sig", sig),
        ("cert", cert),
    ];
    for (field, value) in single_valued {
        if value.is_some_and(|value| has_forbidden_control(value, false)) {
            return Err(RecordError::ControlCharacters { field });
        }
    }
    if common
        .comment
        .is_some_and(|comment| has_forbidden_control(comment, true))
    {
        return Err(RecordError::ControlCharacters { field: "comment" });
    }
    if let Some(policy_hash) = common.policy_hash {
        policy_hash.parse::<ViewHash>()?;
    }
    Ok(())
}

/// The canonical bytes of a record: the sorted-key compact JSON of what it
/// serializes to, without `sig` and `cert`.
pub(super) fn canonical_bytes_of(record: &impl Serialize) -> Vec<u8> {
    let serde_json::Value::Object(fields) =
        serde_json::to_value(record).expect("a record serializes to JSON")
    else {
        unreachable!("a record serializes to a JSON object");
    };
    let sorted: BTreeMap<String, serde_json::Value> = fields
        .into_iter()
        .filter(|(key, _)| key != "sig" && key != "cert")
        .collect();
    serde_json::to_vec(&sorted).expect("a JSON map serializes")
}

//! The record v2: what a project of format 2 reads and writes.
//!
//! A v2 record states one of five things about a node as its local view was
//! when the record was written. Four are judgements: `accept` and `resolved`
//! agree to the shape of the argument in the local view — `accept` on a node
//! of the pro side, `resolved` on one of the con side — `hold` refuses
//! that agreement on either side, and `abstain` states no judgement. The
//! fifth, `release`, ends the hold its `re` names.
//!
//! Beside what a v1 record carries, a v2 record says where the node stood —
//! its `side`, the edges above it (`ancestors`) and its `tags` — which front
//! end it was made in, and, when it is signed, by which key. Signing and
//! verifying are not done here but in [`crate::identity`]: the three fields
//! of a signature are read and written as they are, and a record this module
//! builds from fields without a signature is unsigned. A signed record
//! carries who signed it only once it has been verified
//! ([`Record::verified`]), as every record loaded from a store has.
//!
//! An approver of a v2 record may be an email address: see [`approver_name`]
//! for what a name may be, which is wider than what a v1 record takes.
//!
//! As with v1, the struct's fields are private and every way in validates, so
//! a [`Record`] in hand is a well-formed v2 record. What "well-formed" means
//! is `spec.md` → *Records (v2)*, frozen by the golden vectors under
//! `tests/golden/record/v2/`. There is no compatibility with v1: a v1 line is
//! refused by its version, before any of its fields is read.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::{
    InvalidTarget, InvalidTimestamp, Target, Timestamp, has_forbidden_control, is_reference,
    is_windows_reserved,
};
use crate::graph::Side;
use crate::hash::{InvalidDigest, ViewHash};
use crate::identity::{self, Issuers, SignatureError, Signer};
use crate::lexer::is_tag_name;

/// The record layout version this module writes and reads.
pub const RECORD_VERSION: u64 = 2;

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
struct Signed(Option<Signature>);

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
struct Verified(Option<Signer>);

impl PartialEq for Verified {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Verified {}

/// Everything a record is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordFields {
    /// Where the record is addressed.
    pub target: Target,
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
    pub approver: String,
    pub timestamp: Timestamp,
    /// The current phase when the record is written.
    pub phase: String,
    /// An approver-side reservation: a phase this judgement is placed toward.
    pub until: Option<String>,
    /// A `sha256:<hex>` digest, validated as a spelling only.
    pub policy_hash: Option<String>,
    pub frontend: Frontend,
    /// `None` for an unsigned record.
    pub signature: Option<Signature>,
}

/// One v2 record. See the module docs for what the type guarantees.
///
/// Field order is the storage order, the one `spec.md` lists the fields in.
/// The canonical bytes sort keys instead: see [`Record::canonical_bytes`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Record {
    v: u64,
    target: Target,
    view_hash: ViewHash,
    side: Side,
    label: Label,
    comment: Option<String>,
    re: Option<RecordId>,
    ancestors: Vec<[String; 2]>,
    tags: Vec<String>,
    approver: String,
    timestamp: Timestamp,
    phase: String,
    until: Option<String>,
    policy_hash: Option<String>,
    frontend: Frontend,
    #[serde(flatten)]
    signature: Signed,
    #[serde(skip)]
    signer: Verified,
}

impl Record {
    /// Builds a record from its fields.
    ///
    /// # Errors
    ///
    /// Returns a [`RecordError`] when the fields break a record invariant;
    /// see [`RecordError`] for the list.
    pub fn new(fields: RecordFields) -> Result<Self, RecordError> {
        let record = Self {
            v: RECORD_VERSION,
            target: fields.target,
            view_hash: fields.view_hash,
            side: fields.side,
            label: fields.label,
            comment: fields.comment,
            re: fields.re,
            ancestors: fields.ancestors,
            tags: fields.tags,
            approver: fields.approver,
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

    /// The fields the record was built from: [`Record::new`] of them gives
    /// the record back. With the signature left out, they are what a key
    /// signs to make the signed record of the same judgement.
    #[must_use]
    pub fn fields(&self) -> RecordFields {
        RecordFields {
            target: self.target.clone(),
            view_hash: self.view_hash,
            side: self.side,
            label: self.label,
            comment: self.comment.clone(),
            re: self.re,
            ancestors: self.ancestors.clone(),
            tags: self.tags.clone(),
            approver: self.approver.clone(),
            timestamp: self.timestamp.clone(),
            phase: self.phase.clone(),
            until: self.until.clone(),
            policy_hash: self.policy_hash.clone(),
            frontend: self.frontend,
            signature: self.signature.0.clone(),
        }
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
        if self.v != RECORD_VERSION {
            return Err(RecordError::UnsupportedVersion { found: self.v });
        }
        self.validate_label()?;
        if let Err(reason) = approver_name(&self.approver) {
            return Err(RecordError::InvalidApprover {
                name: self.approver.clone(),
                reason,
            });
        }
        if self.phase.trim().is_empty() {
            return Err(RecordError::Blank { field: "phase" });
        }
        let signature = self.signature.0.as_ref();
        let key_id = signature.map(|s| s.key_id.as_str());
        let sig = signature.map(|s| s.sig.as_str());
        let cert = signature.map(|s| s.cert.as_str());
        let optional = [
            ("comment", self.comment.as_deref()),
            ("until", self.until.as_deref()),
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
            ("phase", Some(self.phase.as_str())),
            ("until", self.until.as_deref()),
            ("key_id", key_id),
            ("sig", sig),
            ("cert", cert),
        ];
        for (field, value) in single_valued {
            if value.is_some_and(|value| has_forbidden_control(value, false)) {
                return Err(RecordError::ControlCharacters { field });
            }
        }
        if self
            .comment
            .as_deref()
            .is_some_and(|comment| has_forbidden_control(comment, true))
        {
            return Err(RecordError::ControlCharacters { field: "comment" });
        }
        if let Some(policy_hash) = &self.policy_hash {
            policy_hash.parse::<ViewHash>()?;
        }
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
        let serde_json::Value::Object(fields) =
            serde_json::to_value(self).expect("a record serializes to JSON")
        else {
            unreachable!("a record serializes to a JSON object");
        };
        let sorted: BTreeMap<String, serde_json::Value> = fields
            .into_iter()
            .filter(|(key, _)| key != "sig" && key != "cert")
            .collect();
        serde_json::to_vec(&sorted).expect("a JSON map serializes")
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

    /// Who made the record; also names the storage file.
    #[must_use]
    pub fn approver(&self) -> &str {
        &self.approver
    }

    #[must_use]
    pub fn timestamp(&self) -> &Timestamp {
        &self.timestamp
    }

    /// The current phase when the record was written.
    #[must_use]
    pub fn phase(&self) -> &str {
        &self.phase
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

/// Why a name cannot be the approver of a v2 record.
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

/// Checks that `name` can be the approver of a v2 record.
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

/// Whether two approver names of v2 records are the name of one approver:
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

/// The raw shape a stored line deserializes to before validation. No key
/// this layout does not know may be there. A key whose value may be `null`
/// may also be left out, as in a v1 line: it reads as `null`, and the
/// canonical bytes spell it so either way.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRecord {
    v: u64,
    target: String,
    view_hash: String,
    side: Side,
    label: Label,
    comment: Option<String>,
    re: Option<String>,
    ancestors: Vec<[String; 2]>,
    tags: Vec<String>,
    approver: String,
    timestamp: String,
    phase: String,
    until: Option<String>,
    policy_hash: Option<String>,
    frontend: Frontend,
    key_id: Option<String>,
    sig: Option<String>,
    cert: Option<String>,
}

/// Only the version of a stored line, read before anything else.
#[derive(Deserialize)]
struct Versioned {
    v: u64,
}

/// The keys of a record with their values, as a deserializer gives them: no
/// key twice. Held whole, so the version can be read before the fields.
struct Keys(serde_json::Map<String, serde_json::Value>);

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

/// A record held as its keys, read in two steps: its version on its own,
/// and its fields only when the version is this layout's. A record of
/// another version then says so, instead of failing on the first field this
/// layout does not know. One without a version that can be read is left to
/// the fields to refuse.
fn from_keys(Keys(keys): Keys) -> Result<Record, ReadError> {
    let version = keys.get("v").and_then(serde_json::Value::as_u64);
    if let Some(found) = version
        && found != RECORD_VERSION
    {
        return Err(RecordError::UnsupportedVersion { found }.into());
    }
    let raw: RawRecord =
        serde_json::from_value(serde_json::Value::Object(keys)).map_err(ReadError::Json)?;
    Ok(Record::try_from(raw)?)
}

impl Record {
    /// Reads one stored line.
    ///
    /// The version is read first, on its own: a line of another version says
    /// so instead of failing on the first field this layout does not know.
    /// Deserializing a record does the same.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError::Json`] when the line is not the JSON object of a
    /// v2 record — a missing or unknown key included — and
    /// [`ReadError::Record`] when it is one that breaks an invariant, a
    /// version other than 2 among them.
    pub fn from_line(line: &str) -> Result<Self, ReadError> {
        // Twice from the text: the version, then the fields.
        let Versioned { v } = serde_json::from_str(line).map_err(ReadError::Json)?;
        if v != RECORD_VERSION {
            return Err(RecordError::UnsupportedVersion { found: v }.into());
        }
        let raw: RawRecord = serde_json::from_str(line).map_err(ReadError::Json)?;
        Ok(Self::try_from(raw)?)
    }
}

impl TryFrom<RawRecord> for Record {
    type Error = RecordError;

    fn try_from(raw: RawRecord) -> Result<Self, Self::Error> {
        // Signed or not is one fact, said by three fields together.
        let signature = match (raw.key_id, raw.sig, raw.cert) {
            (Some(key_id), Some(sig), Some(cert)) => Some(Signature { key_id, sig, cert }),
            (None, None, None) => None,
            _ => return Err(RecordError::PartialSignature),
        };
        let record = Self {
            v: raw.v,
            target: raw.target.parse()?,
            view_hash: raw.view_hash.parse()?,
            side: raw.side,
            label: raw.label,
            comment: raw.comment,
            re: raw.re.as_deref().map(str::parse).transpose()?,
            ancestors: raw.ancestors,
            tags: raw.tags,
            approver: raw.approver,
            timestamp: raw.timestamp.parse()?,
            phase: raw.phase,
            until: raw.until,
            policy_hash: raw.policy_hash,
            frontend: raw.frontend,
            signature: Signed(signature),
            signer: Verified::default(),
        };
        record.validate()?;
        Ok(record)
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

/// Why a stored line is not a v2 record.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error(transparent)]
    Json(serde_json::Error),
    #[error(transparent)]
    Record(#[from] RecordError),
}

/// A record that breaks a v2 invariant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    #[error(
        "record version {found} is not supported: a project of format 2 reads v2 records, and \
         there is no compatibility with v{found}"
    )]
    UnsupportedVersion { found: u64 },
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
}

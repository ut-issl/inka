//! View hashes: the content-addressed identity of what an approver accepted.
//!
//! An acceptance record names a target and a `view_hash`. Evaluation counts that
//! record only while the hash it carries still equals the one recomputed from
//! the current argument, so this module decides — for the whole system — which
//! edits invalidate an acceptance and which do not.
//!
//! What a hash covers is deliberately *local*: a node's own contract text, its
//! deadline annotation, the comments attached to it, and, for a decomposition,
//! the contract text of its direct children with the comments on those child
//! entries. Nothing at grandchild depth is included. Editing a leaf therefore
//! invalidates that leaf's acceptance and its parents' structure acceptances, and
//! stops there: re-acceptance cost stays proportional to the edit.
//!
//! What is excluded is equally deliberate. IDs, file comments, and the
//! `test:` / `veriq:` reference strings are not contract content — an approver
//! judged the claim, not its name, its filing, or where the evidence lives — so
//! renaming a node never asks anyone to accept again. Tags are left out of the
//! v2 layout, which format 2 uses, and are part of the v3 layout of format 3
//! (see below). A
//! deadline *is* content: `until:` is a jointly-accepted decline placed toward
//! the future, and moving it changes what was agreed. A comment is content
//! too: it is presented with its element at review, so what it says is part of
//! what was accepted. Interpolation runs before
//! all of this, so a hash never sees a `{$var}`: changing a value in
//! `values.toml` changes the contract and invalidates exactly the acceptances of
//! the nodes that interpolate it.
//!
//! # Layout
//!
//! The preimage is a flat byte string built from two framing rules:
//!
//! ```text
//! field(bytes) = u64-LE(bytes.len()) ‖ bytes
//! list(items)  = u64-LE(items.len()) ‖ field(item[0]) ‖ field(item[1]) ‖ ...
//! ```
//!
//! Length prefixes make the encoding unambiguous: no concatenation of field
//! contents can imitate a different one, so two distinct local views cannot
//! share a preimage. Each kind then frames its own fields after a domain tag,
//! which keeps a fiat and a structure with identical text apart. An acceptance
//! is made knowing what argues against the node, so the node's direct
//! defeaters are part of what it covers, in the same form as its supporters
//! and no deeper:
//!
//! ```text
//! entries(items) = u64-LE(items.len()) ‖ field(desc[0]) ‖ field(comment[0]) ‖ ...
//!
//! objective = field("inka:objective:v2") ‖ field(desc) ‖ list(annotations)
//!             ‖ list(comments) ‖ entries(supporters) ‖ entries(defeaters)
//! structure = field("inka:structure:v2") ‖ field(desc) ‖ list(annotations)
//!             ‖ list(comments) ‖ entries(supporters) ‖ entries(defeaters)
//! fiat      = field("inka:fiat:v2")      ‖ field(desc) ‖ list(annotations)
//!             ‖ list(comments) ‖ entries(defeaters)
//! bind      = field("inka:bind:v2")      ‖ field(desc) ‖ list(annotations)
//!             ‖ list(comments) ‖ interface ‖ list(assumptions)
//!             ‖ entries(defeaters)
//!
//! interface = field(interface_hash)                 -- the evidence is imported
//!           | field("") ‖ field(kind) ‖ field(reference)
//!                                                   -- it is not: `kind` is `test`
//!                                                      or `veriq`, `reference` the
//!                                                      string the source gives
//! ```
//!
//! `view_hash = SHA-256(preimage)`.
//!
//! Annotations are `key:value` strings sorted by key. Comments are
//! `anchor:text` strings sorted bytewise, one per anchor that carries a
//! comment, the anchor being `block` or a property name: `supporters`,
//! `defeaters` and the others as the DSL spells them. An entry is the
//! contract text of the supporter or defeater and the comment on the entry
//! (empty when there is none); each list of entries is sorted on its own, by
//! text and then comment, bytewise, so reordering a list is not an edit. The
//! bind assumption list is empty until assumption aggregation lands; the slot
//! is framed now so filling it later is not a layout change. Every slot is
//! always framed: a node without defeaters carries an empty `entries`, so no
//! layout is a prefix of another kind's.
//!
//! A bind whose evidence is not imported — a `test:` reference no imported
//! evidence provides, or a `veriq:` reference, which is not evaluated yet —
//! is hashed with what its source gives in place of the interface: an empty
//! field, which no interface hash of 32 bytes can be, then the kind and the
//! string of its reference. Its hash can therefore never be the hash of the
//! bind with any interface, and the hash of a bind whose evidence is
//! imported is as it was.
//!
//! Adding a defeater to a node therefore changes that node's hash and no
//! other, and editing a defeater's text changes the defeater's hash and the
//! hash of each node that lists it; the nodes above those keep theirs. The
//! side of a node is not hashed.
//!
//! The layout is named v2 in its domain tags: the v1 layout of format 1,
//! which read no defeaters, is no longer computed, and its golden vectors
//! under `tests/golden/hash/v1/` stay as they were frozen. An incompatible
//! change ships as a parallel layout with its own domain tags, so recorded
//! acceptances never silently change meaning.
//!
//! This layout is frozen by the golden vectors under `tests/golden/hash/v2/`.
//!
//! # Layout v3
//!
//! Format 3 hashes under v3, which is v2 with domain tags of its own and the
//! node's tags and items after the annotations:
//!
//! ```text
//! objective = field("inka:objective:v3") ‖ field(desc) ‖ list(annotations)
//!             ‖ list(tags) ‖ items ‖ list(comments) ‖ entries(supporters)
//!             ‖ entries(defeaters)
//! structure = field("inka:structure:v3") ‖ field(desc) ‖ list(annotations)
//!             ‖ list(tags) ‖ items ‖ list(comments) ‖ entries(supporters)
//!             ‖ entries(defeaters)
//! fiat      = field("inka:fiat:v3")      ‖ field(desc) ‖ list(annotations)
//!             ‖ list(tags) ‖ items ‖ list(comments) ‖ entries(defeaters)
//! bind      = field("inka:bind:v3")      ‖ field(desc) ‖ list(annotations)
//!             ‖ list(tags) ‖ items ‖ list(comments) ‖ interface
//!             ‖ list(assumptions) ‖ entries(defeaters)
//!
//! items     = u64-LE(table.len()) ‖ table entries ‖ list(positions)
//! ```
//!
//! The tags are the tag names without `#`, sorted bytewise. A policy selects
//! nodes by tag, so a tag decides what a node needs: outside the hash, one
//! could be removed while every acceptance of the node stays. They enter the
//! node's own hash only — an entry is still the listed node's description and
//! the comment on it — so retagging a node asks for that node to be accepted
//! again and no other.
//!
//! `items` is the table of the terms, figures and tables the node refers to,
//! followed by the positions in it that its description refers to. Items are
//! not read yet, so both are empty and the slot is the two counts `0`. It is
//! framed now so that a node that refers to no item keeps its hash when items
//! are read, and the v3 vectors stay valid.
//!
//! This layout is frozen by the golden vectors under `tests/golden/hash/v3/`.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::manifest::Format;
use crate::normalize;
use crate::view::{ArgumentView, Deadline, EvidenceKind, Mode, NodeComments, Property, ViewNode};

/// Bytes in a SHA-256 digest.
const DIGEST_LEN: usize = 32;

/// Prefix every hash this system writes down carries, so the algorithm is
/// legible in a record rather than inferred from a hex length.
const DIGEST_PREFIX: &str = "sha256:";

/// The hash an acceptance record is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ViewHash([u8; DIGEST_LEN]);

impl ViewHash {
    /// The raw digest.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; DIGEST_LEN] {
        &self.0
    }
}

/// Displays as `sha256:<hex>`, the exact spelling an acceptance record stores.
impl fmt::Display for ViewHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_prefixed_hex(f, &self.0)
    }
}

/// Reads the `sha256:<hex>` spelling an acceptance record stores.
impl FromStr for ViewHash {
    type Err = InvalidDigest;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_digest(text).map(Self)
    }
}

/// Serializes as the `sha256:<hex>` string, so a record carrying a view hash
/// writes the exact spelling the spec fixes.
impl Serialize for ViewHash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A content-addressed hash of what a bind block's evidence *checks*.
///
/// Supplied by the evidence provider, not computed here: what identifies an
/// interface is the provider's business, and a bind's view hash only has to
/// commit to whatever the provider named. Including it means editing the test
/// a bind rests on invalidates the bind acceptance, while editing the
/// implementation it exercises does not — CI is then free to re-decide truth
/// without anyone re-accepting validity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InterfaceHash([u8; DIGEST_LEN]);

impl InterfaceHash {
    /// Wraps a digest an evidence provider produced.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; DIGEST_LEN]) -> Self {
        Self(bytes)
    }

    /// The raw digest.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; DIGEST_LEN] {
        &self.0
    }
}

impl fmt::Display for InterfaceHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_prefixed_hex(f, &self.0)
    }
}

/// Reads the `sha256:<hex>` spelling providers and records use.
impl FromStr for InterfaceHash {
    type Err = InvalidDigest;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_digest(text).map(Self)
    }
}

/// Reads `sha256:` followed by 64 hex digits into the raw digest.
fn parse_digest(text: &str) -> Result<[u8; DIGEST_LEN], InvalidDigest> {
    let invalid = || InvalidDigest(text.to_owned());
    let hex = text.strip_prefix(DIGEST_PREFIX).ok_or_else(invalid)?;
    if hex.len() != DIGEST_LEN * 2 {
        return Err(invalid());
    }

    let mut bytes = [0u8; DIGEST_LEN];
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
        // Digit by digit rather than through an integer parser, which
        // would also accept a signed `+ff` as a byte.
        let high = hex_digit(high).ok_or_else(invalid)?;
        let low = hex_digit(low).ok_or_else(invalid)?;
        *byte = (high << 4) | low;
    }
    Ok(bytes)
}

/// The value of one lowercase or uppercase ASCII hex digit.
fn hex_digit(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// A digest string that is not `sha256:` followed by 64 hex digits.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("expected a `sha256:<64 hex digits>` digest, found `{0}`")]
pub struct InvalidDigest(pub String);

/// Everything one acceptance covers, and nothing else.
///
/// The fields are private and each mode has its own constructor, so a local
/// view that the language cannot produce — a fiat with children, a structure
/// with an interface hash — is not constructible either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalView<'a> {
    mode: Mode,
    description: &'a str,
    deadline: Option<&'a Deadline>,
    /// Comments on the node itself and its properties; child-entry comments
    /// travel with the children.
    comments: Option<&'a NodeComments>,
    discharge: Discharge<'a>,
    /// The direct defeaters' entries, in any order: hashing sorts them.
    defeaters: Vec<ChildContract<'a>>,
    /// The layout the view is hashed under, with what only that layout
    /// reads.
    layout: Layout<'a>,
}

/// The layout a local view is hashed under, which the format of its project
/// selects, with the content only that layout reads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Layout<'a> {
    /// The hash v2, of format 2: no tags.
    V2,
    /// The hash v3, of format 3.
    V3 {
        /// The node's tags without `#`, in any order: hashing sorts them.
        tags: Vec<&'a str>,
    },
}

/// One entry of a list — a supporter or a defeater — as the local view of
/// the node that lists it sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildContract<'a> {
    /// The child's contract text.
    pub description: &'a str,
    /// The comment on the parent's entry for this child; empty when none.
    pub comment: &'a str,
}

impl<'a> From<&'a str> for ChildContract<'a> {
    /// A child entry without a comment.
    fn from(description: &'a str) -> Self {
        Self {
            description,
            comment: "",
        }
    }
}

/// How the node is discharged, and the extra content that carries.
///
/// Pairing the payload with the mode in one value rather than leaving a bag of
/// optionals is what lets hashing read the shape it needs without a fallible
/// unwrap in the middle of a frozen layout.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Discharge<'a> {
    /// The direct children's entries, in any order: hashing sorts them.
    Decomposition(Vec<ChildContract<'a>>),
    Evidence(Interface<'a>),
    Assertion,
}

/// What a bind's evidence gives its hash: the interface of the evidence when
/// it is imported, and otherwise the reference its source makes to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interface<'a> {
    Delivered(InterfaceHash),
    Absent {
        kind: EvidenceKind,
        reference: &'a str,
    },
}

impl<'a> LocalView<'a> {
    /// The local view of an objective, which is discharged by decomposition.
    #[must_use]
    pub fn objective<C: Into<ChildContract<'a>>>(
        description: &'a str,
        deadline: Option<&'a Deadline>,
        children: impl IntoIterator<Item = C>,
    ) -> Self {
        Self {
            mode: Mode::Objective,
            description,
            deadline,
            comments: None,
            discharge: Discharge::Decomposition(children.into_iter().map(Into::into).collect()),
            defeaters: Vec::new(),
            layout: Layout::V2,
        }
    }

    /// The local view of a structure, which is discharged by decomposition.
    #[must_use]
    pub fn structure<C: Into<ChildContract<'a>>>(
        description: &'a str,
        deadline: Option<&'a Deadline>,
        children: impl IntoIterator<Item = C>,
    ) -> Self {
        Self {
            mode: Mode::Structure,
            description,
            deadline,
            comments: None,
            discharge: Discharge::Decomposition(children.into_iter().map(Into::into).collect()),
            defeaters: Vec::new(),
            layout: Layout::V2,
        }
    }

    /// The local view of a bind, which is discharged against evidence.
    #[must_use]
    pub fn bind(
        description: &'a str,
        deadline: Option<&'a Deadline>,
        interface: InterfaceHash,
    ) -> Self {
        Self {
            mode: Mode::Bind,
            description,
            deadline,
            comments: None,
            discharge: Discharge::Evidence(Interface::Delivered(interface)),
            defeaters: Vec::new(),
            layout: Layout::V2,
        }
    }

    /// The local view of a bind whose evidence is not imported, hashed with
    /// the `kind` and the string of the reference its source makes in place
    /// of an interface: see the module documentation.
    #[must_use]
    pub fn bind_without_evidence(
        description: &'a str,
        deadline: Option<&'a Deadline>,
        kind: EvidenceKind,
        reference: &'a str,
    ) -> Self {
        Self {
            mode: Mode::Bind,
            description,
            deadline,
            comments: None,
            discharge: Discharge::Evidence(Interface::Absent { kind, reference }),
            defeaters: Vec::new(),
            layout: Layout::V2,
        }
    }

    /// Whether this is the local view of a bind whose evidence is not
    /// imported.
    #[must_use]
    pub fn without_evidence(&self) -> bool {
        matches!(
            self.discharge,
            Discharge::Evidence(Interface::Absent { .. })
        )
    }

    /// The local view of a fiat, which is accepted without further argument.
    #[must_use]
    pub fn fiat(description: &'a str, deadline: Option<&'a Deadline>) -> Self {
        Self {
            mode: Mode::Fiat,
            description,
            deadline,
            comments: None,
            discharge: Discharge::Assertion,
            defeaters: Vec::new(),
            layout: Layout::V2,
        }
    }

    /// Adds the comments on the node itself and on its properties.
    ///
    /// Comments on child entries are not read from here: they are part of
    /// each [`ChildContract`].
    #[must_use]
    pub fn with_comments(self, comments: &'a NodeComments) -> Self {
        Self {
            comments: Some(comments),
            ..self
        }
    }

    /// Adds the entries of the node's `defeaters:` list, which a node of any
    /// mode may carry.
    #[must_use]
    pub fn with_defeaters<C: Into<ChildContract<'a>>>(
        self,
        defeaters: impl IntoIterator<Item = C>,
    ) -> Self {
        Self {
            defeaters: defeaters.into_iter().map(Into::into).collect(),
            ..self
        }
    }

    /// Makes this the local view of the hash v3, which format 3 uses, with
    /// the node's `tags`, written without `#`.
    ///
    /// The constructors give the view of the hash v2; a node of format 3
    /// takes this even when it has no tags, since its domain tags are those
    /// of v3 whatever it carries.
    #[must_use]
    pub fn in_v3(self, tags: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            layout: Layout::V3 {
                tags: tags.into_iter().collect(),
            },
            ..self
        }
    }

    /// Assembles the local view of one projected node.
    ///
    /// The format of `view` selects the layout: the hash v2 in format 2, and
    /// the hash v3, with the node's tags, in format 3.
    ///
    /// `interface` is the evidence interface hash and is consulted for bind
    /// nodes only; every other mode ignores it. A bind given none is the bind
    /// whose evidence is not imported, hashed with its reference
    /// ([`LocalView::bind_without_evidence`]).
    ///
    /// # Errors
    ///
    /// Returns [`LocalViewError::MissingInterfaceHash`] when a bind node
    /// without an evidence reference is given no interface hash, and [`LocalViewError::UndefinedChild`] when a
    /// node names a child the view does not define. A view projected from a
    /// built graph never contains an unresolved reference, so the latter says
    /// the view was assembled by hand and is incomplete.
    pub fn of_node(
        view: &'a ArgumentView,
        node: &'a ViewNode,
        interface: Option<InterfaceHash>,
    ) -> Result<Self, LocalViewError> {
        let deadline = node.deadline.as_ref();
        let local = match node.mode {
            Mode::Objective => {
                Self::objective(&node.description, deadline, child_contracts(view, node)?)
            }
            Mode::Structure => {
                Self::structure(&node.description, deadline, child_contracts(view, node)?)
            }
            Mode::Fiat => Self::fiat(&node.description, deadline),
            Mode::Bind => match (interface, &node.evidence) {
                (Some(interface), _) => Self::bind(&node.description, deadline, interface),
                (None, Some(reference)) => Self::bind_without_evidence(
                    &node.description,
                    deadline,
                    reference.kind,
                    &reference.target,
                ),
                (None, _) => {
                    return Err(LocalViewError::MissingInterfaceHash {
                        id: node.id.clone(),
                    });
                }
            },
        };
        let local = local
            .with_comments(&node.comments)
            .with_defeaters(defeater_contracts(view, node)?);
        Ok(match view.format {
            Format::V2 => local,
            Format::V3 => local.in_v3(node.tags.iter().map(String::as_str)),
        })
    }

    /// The components of this local view in the form they are stored in
    /// beside the records.
    #[must_use]
    pub fn stored(&self) -> StoredView {
        let entries = |entries: &[ChildContract<'_>]| -> Vec<StoredEntry> {
            sorted_entries(entries)
                .into_iter()
                .map(|(description, comment)| StoredEntry {
                    description,
                    comment: (!comment.is_empty()).then(|| comment.to_owned()),
                })
                .collect()
        };
        let mut comments = BTreeMap::new();
        if let Some(node) = self.comments {
            if let Some(block) = &node.block {
                comments.insert("block".to_owned(), block.clone());
            }
            for (property, text) in &node.properties {
                comments.insert(property.name().to_owned(), text.clone());
            }
        }
        let (supporters, interface_hash, evidence) = match &self.discharge {
            Discharge::Decomposition(supporters) => (entries(supporters), None, None),
            Discharge::Evidence(Interface::Delivered(interface)) => {
                (Vec::new(), Some(interface.to_string()), None)
            }
            Discharge::Evidence(Interface::Absent { kind, reference }) => (
                Vec::new(),
                None,
                Some(StoredEvidence {
                    kind: *kind,
                    reference: (*reference).to_owned(),
                }),
            ),
            Discharge::Assertion => (Vec::new(), None, None),
        };
        let tags = match &self.layout {
            Layout::V2 => None,
            Layout::V3 { tags } => Some(
                sorted_tags(tags)
                    .into_iter()
                    .map(|tag| (*tag).to_owned())
                    .collect(),
            ),
        };
        StoredView {
            kind: self.mode,
            description: normalize::description(self.description),
            deadline: self.deadline.cloned(),
            comments,
            supporters,
            defeaters: entries(&self.defeaters),
            interface_hash,
            evidence,
            tags,
        }
    }

    /// Computes the view hash; see the module documentation for the layout.
    ///
    /// Descriptions are normalized here rather than trusted to arrive
    /// normalized: normalization is idempotent, so a caller that already
    /// normalized pays nothing, and one that did not cannot produce a hash
    /// that disagrees with everyone else's.
    #[must_use]
    pub fn view_hash(&self) -> ViewHash {
        let mut preimage = Preimage::default();
        preimage.field(domain_tag(self.mode, &self.layout).as_bytes());
        preimage.field(normalize::description(self.description).as_bytes());
        preimage.list(&annotations(self.deadline));
        if let Layout::V3 { tags } = &self.layout {
            preimage.list(&sorted_tags(tags));
            // The items: the table of the terms, figures and tables the node
            // refers to, and the positions in it its description refers to.
            // Items are not read yet, so the node refers to none, and both
            // lists are empty. Framed now so that reading them is not a
            // layout change for a node that refers to no item.
            preimage.list::<&[u8]>(&[]);
            preimage.list::<&[u8]>(&[]);
        }
        preimage.list(&canonical_comments(self.comments));

        match &self.discharge {
            Discharge::Decomposition(supporters) => {
                preimage.entries(&sorted_entries(supporters));
            }
            Discharge::Evidence(interface) => {
                preimage.interface(interface);
                // The assumption slot: empty until assumption aggregation
                // lands, and framed so that filling it is not a layout
                // change that would invalidate every recorded bind acceptance.
                preimage.list::<String>(&[]);
            }
            Discharge::Assertion => {}
        }
        // Last on every kind, and framed when empty too.
        preimage.entries(&sorted_entries(&self.defeaters));

        ViewHash(Sha256::digest(preimage.finish()).into())
    }
}

/// The components a view hash is computed from, as they are stored beside
/// the records: `records/views/<hash in hex>.json`.
///
/// A record names a hash, which says which text was judged only to someone
/// who still has that text. This is the text: enough to read what the
/// judgement was made on, and enough to recompute the hash, so a stored view
/// whose content does not match its name can be told.
///
/// The form is the canonical one — descriptions normalized, each list in the
/// order the hash reads it — so one hash has one stored form. The text is the
/// text after interpolation: a value used in it stays in the store when it is
/// taken out of the argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct StoredView {
    /// The mode of the node, which selects the domain tag.
    pub kind: Mode,
    /// The node's own description, normalized.
    pub description: String,
    /// The deadline annotations, when the node has any.
    pub deadline: Option<Deadline>,
    /// The comments on the node and its properties, by anchor: `block`, or
    /// the property name the v2 layout hashes.
    pub comments: BTreeMap<String, String>,
    /// The entries of `supporters:`; empty on a bind and a fiat.
    pub supporters: Vec<StoredEntry>,
    /// The entries of `defeaters:`.
    pub defeaters: Vec<StoredEntry>,
    /// A bind's evidence interface hash, as `sha256:<hex>`; `null` otherwise.
    pub interface_hash: Option<String>,
    /// The reference of a bind whose evidence is not imported, which its
    /// hash is made with in place of an interface hash. Absent on every
    /// other view, so a stored view of anything else reads as it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub evidence: Option<StoredEvidence>,
    /// The tags of the node without `#`, sorted bytewise, on a view of the
    /// hash v3, which format 3 uses: present there even when the node has no
    /// tags, since it is what says the view is of v3. Absent on a view of the
    /// hash v2, so a stored view of format 2 reads as it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub tags: Option<Vec<String>>,
}

/// The reference of a bind whose evidence is not imported, as a
/// [`StoredView`] keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct StoredEvidence {
    /// `test` or `veriq`.
    pub kind: EvidenceKind,
    /// The string the source gives the reference.
    pub reference: String,
}

/// One list entry of a [`StoredView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct StoredEntry {
    /// The listed node's description, normalized.
    pub description: String,
    /// The comment on the entry; `null` when it has none.
    pub comment: Option<String>,
}

/// Stored components that are not those of any local view.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoredViewError {
    #[error("`{0}` is not an anchor a comment attaches to")]
    UnknownAnchor(String),
    #[error("a {} takes no supporters", .0.name())]
    UnexpectedSupporters(Mode),
    #[error(
        "a bind is hashed with its evidence interface hash, or with the reference of evidence \
         that is not imported, and no other kind has either"
    )]
    InterfaceHash,
    #[error(transparent)]
    Digest(#[from] InvalidDigest),
}

impl StoredView {
    /// The view hash of the stored components: what the file that holds them
    /// is named after. It is the hash v3 when the components hold `tags`, and
    /// the hash v2 when they do not.
    ///
    /// # Errors
    ///
    /// Returns a [`StoredViewError`] when the components are not those of a
    /// local view: an anchor no comment attaches to, supporters on a bind or
    /// a fiat, an interface hash anywhere but on a bind.
    pub fn view_hash(&self) -> Result<ViewHash, StoredViewError> {
        let mut comments = NodeComments::default();
        for (anchor, text) in &self.comments {
            if anchor == "block" {
                comments.block = Some(text.clone());
                continue;
            }
            let property = Property::ALL
                .into_iter()
                .find(|property| property.name() == anchor)
                .ok_or_else(|| StoredViewError::UnknownAnchor(anchor.clone()))?;
            comments.properties.insert(property, text.clone());
        }
        let deadline = self.deadline.as_ref();
        let interface = self
            .interface_hash
            .as_deref()
            .map(str::parse::<InterfaceHash>)
            .transpose()?;
        let local = match (self.kind, interface, &self.evidence) {
            (Mode::Bind, Some(interface), None) => {
                LocalView::bind(&self.description, deadline, interface)
            }
            (Mode::Bind, None, Some(evidence)) => LocalView::bind_without_evidence(
                &self.description,
                deadline,
                evidence.kind,
                &evidence.reference,
            ),
            (Mode::Bind, ..) | (_, Some(_), _) | (_, _, Some(_)) => {
                return Err(StoredViewError::InterfaceHash);
            }
            (Mode::Fiat, None, None) => LocalView::fiat(&self.description, deadline),
            (Mode::Objective, None, None) => LocalView::objective(
                &self.description,
                deadline,
                stored_contracts(&self.supporters),
            ),
            (Mode::Structure, None, None) => LocalView::structure(
                &self.description,
                deadline,
                stored_contracts(&self.supporters),
            ),
        };
        if matches!(self.kind, Mode::Bind | Mode::Fiat) && !self.supporters.is_empty() {
            return Err(StoredViewError::UnexpectedSupporters(self.kind));
        }
        let local = local
            .with_comments(&comments)
            .with_defeaters(stored_contracts(&self.defeaters));
        let local = match &self.tags {
            None => local,
            Some(tags) => local.in_v3(tags.iter().map(String::as_str)),
        };
        Ok(local.view_hash())
    }
}

/// The entries of a stored list as the hash reads them.
fn stored_contracts(entries: &[StoredEntry]) -> Vec<ChildContract<'_>> {
    entries
        .iter()
        .map(|entry| ChildContract {
            description: &entry.description,
            comment: entry.comment.as_deref().unwrap_or(""),
        })
        .collect()
}

/// A local view that could not be assembled from a projected node.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LocalViewError {
    #[error("bind `{id}` cannot be hashed without its evidence interface hash")]
    MissingInterfaceHash { id: String },
    #[error("node `{parent}` names a child `{child}` the view does not define")]
    UndefinedChild { parent: String, child: String },
}

/// The domain tag separating the four kinds of hash, and each layout from
/// the other.
fn domain_tag(mode: Mode, layout: &Layout<'_>) -> &'static str {
    match (layout, mode) {
        (Layout::V2, Mode::Objective) => "inka:objective:v2",
        (Layout::V2, Mode::Structure) => "inka:structure:v2",
        (Layout::V2, Mode::Bind) => "inka:bind:v2",
        (Layout::V2, Mode::Fiat) => "inka:fiat:v2",
        (Layout::V3 { .. }, Mode::Objective) => "inka:objective:v3",
        (Layout::V3 { .. }, Mode::Structure) => "inka:structure:v3",
        (Layout::V3 { .. }, Mode::Bind) => "inka:bind:v3",
        (Layout::V3 { .. }, Mode::Fiat) => "inka:fiat:v3",
    }
}

/// The canonical form of a node's tags: the names without `#`, sorted
/// bytewise, so that reordering them is not an edit.
fn sorted_tags<'a>(tags: &[&'a str]) -> Vec<&'a str> {
    let mut sorted = tags.to_vec();
    sorted.sort_unstable();
    sorted
}

/// The entries of one list in their canonical order: each as its normalized
/// text and its comment, sorted bytewise on the text and then the comment,
/// so that reordering a list is a filing change, not a contract change.
fn sorted_entries<'a>(entries: &[ChildContract<'a>]) -> Vec<(String, &'a str)> {
    let mut sorted: Vec<(String, &str)> = entries
        .iter()
        .map(|entry| (normalize::description(entry.description), entry.comment))
        .collect();
    sorted.sort_unstable();
    sorted
}

/// The canonical form of a node's annotations: `key:value` sorted by key.
///
/// Only the deadline group is annotation content today.
fn annotations(deadline: Option<&Deadline>) -> Vec<String> {
    let Some(deadline) = deadline else {
        return Vec::new();
    };
    let promote = deadline.promote.map(|mode| match mode {
        Mode::Objective => "objective",
        Mode::Structure => "structure",
        Mode::Bind => "bind",
        Mode::Fiat => "fiat",
    });

    let mut pairs: Vec<(&str, &str)> = vec![("until", &deadline.until)];
    if let Some(promote) = promote {
        pairs.push(("promote", promote));
    }
    pairs.sort_unstable_by_key(|&(key, _)| key);
    pairs
        .into_iter()
        .map(|(key, value)| format!("{key}:{value}"))
        .collect()
}

/// The canonical form of the comments on a node and its properties:
/// `anchor:text`, sorted bytewise, each property under the name the DSL
/// spells, so the `supporters:` property is anchored `supporters`.
///
/// The text is taken as attached: it is already NFC, with each line's `//`,
/// leading space, and trailing whitespace removed.
fn canonical_comments(comments: Option<&NodeComments>) -> Vec<String> {
    let Some(comments) = comments else {
        return Vec::new();
    };
    let mut canonical: Vec<String> = comments
        .block
        .iter()
        .map(|text| format!("block:{text}"))
        .chain(
            comments
                .properties
                .iter()
                .map(|(property, text): (&Property, _)| format!("{}:{text}", property.name())),
        )
        .collect();
    canonical.sort_unstable();
    canonical
}

/// A node's direct defeater entries, in declaration order.
fn defeater_contracts<'a>(
    view: &'a ArgumentView,
    node: &'a ViewNode,
) -> Result<Vec<ChildContract<'a>>, LocalViewError> {
    node.defeaters
        .iter()
        .map(|entry| {
            let description = view
                .node(&entry.id)
                .map(|defeater| defeater.description.as_str())
                .ok_or_else(|| LocalViewError::UndefinedChild {
                    parent: node.id.clone(),
                    child: entry.id.clone(),
                })?;
            Ok(ChildContract {
                description,
                comment: entry.comment.as_deref().unwrap_or(""),
            })
        })
        .collect()
}

/// A node's direct child entries, in declaration order.
fn child_contracts<'a>(
    view: &'a ArgumentView,
    node: &'a ViewNode,
) -> Result<Vec<ChildContract<'a>>, LocalViewError> {
    node.children
        .iter()
        .map(|child| {
            let description = view
                .node(child)
                .map(|child| child.description.as_str())
                .ok_or_else(|| LocalViewError::UndefinedChild {
                    parent: node.id.clone(),
                    child: child.clone(),
                })?;
            // Keyed by child id, which is sound because a graph never holds the
            // same child twice under one parent: building it rejects that.
            let comment = node.comments.children.get(child).map_or("", String::as_str);
            Ok(ChildContract {
                description,
                comment,
            })
        })
        .collect()
}

/// The length-prefixed byte string a view hash is taken over.
#[derive(Default)]
pub(crate) struct Preimage(Vec<u8>);

impl Preimage {
    /// Appends `u64-LE(len) ‖ bytes`.
    pub(crate) fn field(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(&length(bytes.len()));
        self.0.extend_from_slice(bytes);
    }

    /// Appends `u64-LE(count)` followed by each element as a field.
    pub(crate) fn list<T: AsRef<[u8]>>(&mut self, items: &[T]) {
        self.0.extend_from_slice(&length(items.len()));
        for item in items {
            self.field(item.as_ref());
        }
    }

    /// Appends `u64-LE(count)` followed by each entry as two fields.
    pub(crate) fn entries<A: AsRef<[u8]>, B: AsRef<[u8]>>(&mut self, entries: &[(A, B)]) {
        self.0.extend_from_slice(&length(entries.len()));
        for (first, second) in entries {
            self.field(first.as_ref());
            self.field(second.as_ref());
        }
    }

    /// What a bind's evidence gives its hash: the interface hash as one
    /// field, or, for evidence that is not imported, an empty field and then
    /// the kind and the string of the reference.
    fn interface(&mut self, interface: &Interface<'_>) {
        match interface {
            Interface::Delivered(interface) => self.field(interface.as_bytes()),
            Interface::Absent { kind, reference } => {
                self.field(&[]);
                self.field(kind.name().as_bytes());
                self.field(reference.as_bytes());
            }
        }
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.0
    }
}

/// A length as the eight little-endian bytes the framing prescribes.
fn length(value: usize) -> [u8; 8] {
    u64::try_from(value)
        .expect("a description or list length fits in u64")
        .to_le_bytes()
}

fn write_prefixed_hex(f: &mut fmt::Formatter<'_>, bytes: &[u8; DIGEST_LEN]) -> fmt::Result {
    f.write_str(DIGEST_PREFIX)?;
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::BTreeMap;

    use crate::graph::EdgeKind;
    use crate::view::{Property, ViewEdge, ViewNode};

    const INTERFACE: InterfaceHash = InterfaceHash::from_bytes([0x11; DIGEST_LEN]);

    const NO_CHILDREN: [&str; 0] = [];

    fn deadline(until: &str, promote: Option<Mode>) -> Deadline {
        Deadline {
            until: until.to_owned(),
            promote,
        }
    }

    fn block_comment(text: &str) -> NodeComments {
        NodeComments {
            block: Some(text.to_owned()),
            ..NodeComments::default()
        }
    }

    fn property_comment(property: Property, text: &str) -> NodeComments {
        NodeComments {
            properties: BTreeMap::from([(property, text.to_owned())]),
            ..NodeComments::default()
        }
    }

    fn commented<'a>(description: &'a str, comment: &'a str) -> ChildContract<'a> {
        ChildContract {
            description,
            comment,
        }
    }

    #[test]
    fn the_four_kinds_never_share_a_hash_for_the_same_text() {
        // Arrange & Act: identical text, identical (absent) annotations.
        let objective = LocalView::objective("the claim", None, NO_CHILDREN).view_hash();
        let structure = LocalView::structure("the claim", None, NO_CHILDREN).view_hash();
        let fiat = LocalView::fiat("the claim", None).view_hash();
        let bind = LocalView::bind("the claim", None, INTERFACE).view_hash();

        // Assert: the domain tag separates them.
        let distinct = [objective, structure, fiat, bind];
        for (index, left) in distinct.iter().enumerate() {
            for right in &distinct[index + 1..] {
                assert_ne!(left, right);
            }
        }
    }

    #[test]
    fn reordering_children_leaves_the_hash_alone() {
        // Arrange & Act
        let declared = LocalView::structure("parent", None, vec!["alpha", "beta"]).view_hash();
        let reordered = LocalView::structure("parent", None, vec!["beta", "alpha"]).view_hash();

        // Assert: a `children:` list is filing, not contract content.
        assert_eq!(declared, reordered);
    }

    #[test]
    fn a_changed_child_description_changes_the_parents_hash() {
        let before = LocalView::structure("parent", None, vec!["alpha"]).view_hash();
        let after = LocalView::structure("parent", None, vec!["alpha edited"]).view_hash();

        assert_ne!(before, after);
    }

    #[test]
    fn adding_a_child_changes_the_hash_even_when_it_repeats_one() {
        // Arrange & Act: the element count is framed, so a duplicate is not
        // absorbed into its twin.
        let one = LocalView::structure("parent", None, vec!["alpha"]).view_hash();
        let two = LocalView::structure("parent", None, vec!["alpha", "alpha"]).view_hash();

        assert_ne!(one, two);
    }

    #[test]
    fn framing_keeps_a_split_description_from_imitating_a_joined_one() {
        // Arrange & Act: without length prefixes both would concatenate to the
        // same bytes.
        let split = LocalView::structure("ab", None, vec!["cd", "ef"]).view_hash();
        let joined = LocalView::structure("abc", None, vec!["d", "ef"]).view_hash();

        assert_ne!(split, joined);
    }

    #[test]
    fn internal_line_breaks_and_spacing_are_contract_content() {
        // Arrange & Act
        let broken = LocalView::fiat("the sun angle\nwithin 30 deg", None).view_hash();
        let joined = LocalView::fiat("the sun angle within 30 deg", None).view_hash();
        let spaced = LocalView::fiat("the sun angle  within 30 deg", None).view_hash();

        // Assert: near-verbatim, so none of these are the same contract.
        assert_ne!(broken, joined);
        assert_ne!(joined, spaced);
    }

    #[test]
    fn normalization_equivalent_text_hashes_the_same() {
        // Arrange: fence indentation, CRLF, trailing spaces, and blank padding
        // differ; the contract does not.
        let raw = "\r\n  first line   \r\n\r\n    second line\r\n  \r\n";
        let normalized = "first line\n\n  second line";

        // Act & Assert
        assert_eq!(
            LocalView::fiat(raw, None).view_hash(),
            LocalView::fiat(normalized, None).view_hash()
        );
    }

    #[test]
    fn a_deadline_is_contract_content() {
        let bare = LocalView::fiat("taken as given", None).view_hash();
        let dated = deadline("M3", None);
        let dated = LocalView::fiat("taken as given", Some(&dated)).view_hash();

        assert_ne!(bare, dated);
    }

    #[test]
    fn every_part_of_a_deadline_changes_the_hash() {
        let base = deadline("M3", Some(Mode::Bind));
        let later = deadline("M4", Some(Mode::Bind));
        let repromoted = deadline("M3", Some(Mode::Structure));

        let hash = |d: &Deadline| LocalView::fiat("taken as given", Some(d)).view_hash();
        assert_ne!(hash(&base), hash(&later));
        assert_ne!(hash(&base), hash(&repromoted));
    }

    #[test]
    fn annotations_are_key_value_strings_sorted_by_key() {
        // Arrange
        let deadline = deadline("M3", Some(Mode::Bind));

        // Act
        let canonical = annotations(Some(&deadline));

        // Assert: the spelling `spec.md` fixes.
        assert_eq!(canonical, ["promote:bind", "until:M3"]);
    }

    #[test]
    fn comments_are_anchor_text_strings_sorted_bytewise() {
        // Arrange
        let comments = NodeComments {
            block: Some("shared with momentum_ok".to_owned()),
            properties: BTreeMap::from([
                (
                    Property::Until,
                    "awaiting the mass-properties test".to_owned(),
                ),
                (Property::Supporters, "grouped by axis".to_owned()),
            ]),
            children: BTreeMap::from([("a".to_owned(), "not listed here".to_owned())]),
        };

        // Act & Assert: the spelling `spec.md` fixes; child-entry comments
        // travel with the children instead.
        assert_eq!(
            canonical_comments(Some(&comments)),
            [
                "block:shared with momentum_ok",
                "supporters:grouped by axis",
                "until:awaiting the mass-properties test",
            ]
        );
    }

    #[test]
    fn a_comment_is_contract_content() {
        let bare = LocalView::fiat("taken as given", None).view_hash();
        let noted = block_comment("measured later");
        let noted = LocalView::fiat("taken as given", None)
            .with_comments(&noted)
            .view_hash();

        assert_ne!(bare, noted);
    }

    #[test]
    fn the_same_text_on_different_anchors_is_a_different_contract() {
        let on_block = block_comment("why");
        let on_until = property_comment(Property::Until, "why");
        let dated = deadline("M3", None);
        let hash = |comments: &NodeComments| {
            LocalView::fiat("taken as given", Some(&dated))
                .with_comments(comments)
                .view_hash()
        };

        assert_ne!(hash(&on_block), hash(&on_until));
    }

    #[test]
    fn a_comment_on_a_child_entry_changes_the_parents_hash() {
        let plain = LocalView::structure("parent", None, ["alpha"]).view_hash();
        let noted =
            LocalView::structure("parent", None, [commented("alpha", "why alpha")]).view_hash();

        assert_ne!(plain, noted);
    }

    #[test]
    fn reordering_commented_children_leaves_the_hash_alone() {
        let declared = LocalView::structure(
            "parent",
            None,
            [commented("alpha", "first"), commented("beta", "second")],
        )
        .view_hash();
        let reordered = LocalView::structure(
            "parent",
            None,
            [commented("beta", "second"), commented("alpha", "first")],
        )
        .view_hash();

        assert_eq!(declared, reordered);
    }

    #[test]
    fn a_child_comment_stays_with_its_child() {
        // Arrange & Act: the same two comments, swapped between the entries.
        let one = LocalView::structure(
            "parent",
            None,
            [commented("alpha", "x"), commented("beta", "y")],
        )
        .view_hash();
        let other = LocalView::structure(
            "parent",
            None,
            [commented("alpha", "y"), commented("beta", "x")],
        )
        .view_hash();

        // Assert
        assert_ne!(one, other);
    }

    #[test]
    fn a_node_without_a_deadline_has_no_annotations() {
        assert_eq!(annotations(None), [] as [String; 0]);
    }

    #[test]
    fn the_evidence_interface_hash_is_part_of_a_bind_hash() {
        // Arrange & Act: same contract, a different test behind it.
        let one = LocalView::bind("checked in CI", None, INTERFACE).view_hash();
        let other = LocalView::bind(
            "checked in CI",
            None,
            InterfaceHash::from_bytes([0x22; DIGEST_LEN]),
        )
        .view_hash();

        assert_ne!(one, other);
    }

    #[test]
    fn a_view_hash_displays_as_a_prefixed_lowercase_digest() {
        // Arrange & Act
        let rendered = LocalView::fiat("taken as given", None)
            .view_hash()
            .to_string();

        // Assert
        let hex = rendered
            .strip_prefix("sha256:")
            .expect("a view hash names its algorithm");
        assert_eq!(hex.len(), 64);
        assert!(
            hex.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase())
        );
    }

    #[test]
    fn an_interface_hash_round_trips_through_its_displayed_form() {
        // Arrange
        let original = InterfaceHash::from_bytes([0xab; DIGEST_LEN]);

        // Act
        let parsed: InterfaceHash = original
            .to_string()
            .parse()
            .expect("the displayed form parses back");

        // Assert
        assert_eq!(parsed, original);
    }

    #[test]
    fn rejects_a_digest_string_that_is_not_a_prefixed_sha256() {
        for text in [
            "0000000000000000000000000000000000000000000000000000000000000000",
            "sha256:abc",
            "sha512:0000000000000000000000000000000000000000000000000000000000000000",
            "sha256:zz00000000000000000000000000000000000000000000000000000000000000",
            // An integer parser would read the first byte as `+f`.
            "sha256:+f00000000000000000000000000000000000000000000000000000000000000",
        ] {
            assert_eq!(
                text.parse::<InterfaceHash>(),
                Err(InvalidDigest(text.to_owned())),
                "`{text}` should not parse"
            );
        }
    }

    /// A two-node view: one structure over one fiat.
    fn view() -> ArgumentView {
        ArgumentView {
            nodes: vec![
                ViewNode {
                    id: "leaf".to_owned(),
                    mode: Mode::Fiat,
                    namespace: "safety".to_owned(),
                    file: String::new(),
                    description: "taken as given".to_owned(),
                    tags: Vec::new(),
                    evidence: None,
                    deadline: None,
                    children: Vec::new(),
                    defeaters: Vec::new(),
                    side: None,
                    comments: NodeComments::default(),
                },
                ViewNode {
                    id: "root".to_owned(),
                    mode: Mode::Structure,
                    namespace: "safety".to_owned(),
                    file: String::new(),
                    description: "the claim".to_owned(),
                    tags: Vec::new(),
                    evidence: None,
                    deadline: None,
                    children: vec!["leaf".to_owned()],
                    defeaters: Vec::new(),
                    side: None,
                    comments: NodeComments {
                        children: BTreeMap::from([("leaf".to_owned(), "why".to_owned())]),
                        ..NodeComments::default()
                    },
                },
            ],
            edges: vec![ViewEdge {
                parent: "root".to_owned(),
                child: "leaf".to_owned(),
                kind: EdgeKind::Supporter,
            }],
            roots: Vec::new(),
            format: crate::manifest::Format::V2,
            declared_at: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn assembles_a_local_view_from_a_projected_node() {
        // Arrange
        let view = view();
        let root = view.node("root").expect("the fixture defines root");

        // Act
        let local = LocalView::of_node(&view, root, None).expect("a structure needs no interface");

        // Assert: the parent's own text plus its children's entries, and
        // nothing else.
        let comments = &view.nodes[1].comments;
        assert_eq!(
            local,
            LocalView::structure("the claim", None, [commented("taken as given", "why")])
                .with_comments(comments)
        );
    }

    #[test]
    fn refuses_to_hash_a_bind_without_its_interface_hash() {
        // Arrange
        let mut view = view();
        view.nodes[1].mode = Mode::Bind;
        view.nodes[1].children.clear();
        let bind = view.node("root").expect("the fixture defines root");

        // Act
        let error = LocalView::of_node(&view, bind, None).expect_err("a bind needs evidence");

        // Assert
        assert_eq!(
            error,
            LocalViewError::MissingInterfaceHash {
                id: "root".to_owned()
            }
        );
    }

    #[test]
    fn reports_a_child_the_view_does_not_define() {
        // Arrange: a hand-built view; a projected one cannot contain this.
        let mut view = view();
        view.nodes[1].children = vec!["absent".to_owned()];
        let root = view.node("root").expect("the fixture defines root");

        // Act
        let error = LocalView::of_node(&view, root, None).expect_err("the child is undefined");

        // Assert
        assert_eq!(
            error,
            LocalViewError::UndefinedChild {
                parent: "root".to_owned(),
                child: "absent".to_owned(),
            }
        );
    }

    #[test]
    fn ignores_an_interface_hash_offered_to_a_non_bind_node() {
        // Arrange
        let view = view();
        let root = view.node("root").expect("the fixture defines root");

        // Act
        let offered = LocalView::of_node(&view, root, Some(INTERFACE)).expect("a structure builds");
        let plain = LocalView::of_node(&view, root, None).expect("a structure builds");

        // Assert: only a bind is discharged against evidence.
        assert_eq!(offered.view_hash(), plain.view_hash());
    }

    #[test]
    fn a_view_of_format_3_is_hashed_under_v3_with_the_tags_of_its_node() {
        // Arrange
        let mut view = view();
        view.format = crate::manifest::Format::V3;
        view.nodes[0].tags = vec!["thermal".to_owned(), "eps".to_owned()];
        let leaf = view.node("leaf").expect("the fixture defines leaf");

        // Act
        let local = LocalView::of_node(&view, leaf, None).expect("a fiat builds");

        // Assert
        assert_eq!(
            local,
            LocalView::fiat("taken as given", None)
                .with_comments(&leaf.comments)
                .in_v3(["thermal", "eps"])
        );
    }

    #[test]
    fn a_stored_view_of_v3_holds_its_tags_sorted_and_says_v3_without_tags_too() {
        // Arrange
        let tagged = LocalView::fiat("claim", None).in_v3(["zeta", "alpha"]);
        let untagged = LocalView::fiat("claim", None).in_v3([]);
        let v2 = LocalView::fiat("claim", None);

        // Act
        let stored = [tagged.stored(), untagged.stored(), v2.stored()];
        let json: Vec<serde_json::Value> = stored
            .iter()
            .map(|view| serde_json::to_value(view).expect("serializes"))
            .collect();

        // Assert: the key is there on a view of v3, even empty, and absent
        // on a view of v2, which reads as it always did.
        assert_eq!(json[0]["tags"], serde_json::json!(["alpha", "zeta"]));
        assert_eq!(json[1]["tags"], serde_json::json!([]));
        assert_eq!(json[2].get("tags"), None);
        for (view, local) in stored.iter().zip([&tagged, &untagged, &v2]) {
            assert_eq!(view.view_hash(), Ok(local.view_hash()));
        }
    }

    #[test]
    fn v3_keeps_apart_what_v2_does_and_v2_from_itself() {
        // Arrange & Act
        let v2 = LocalView::fiat("claim", None).view_hash();
        let untagged = LocalView::fiat("claim", None).in_v3([]).view_hash();
        let tagged = LocalView::fiat("claim", None).in_v3(["eps"]).view_hash();
        let reordered = LocalView::fiat("claim", None).in_v3(["b", "a"]).view_hash();
        let sorted = LocalView::fiat("claim", None).in_v3(["a", "b"]).view_hash();
        // A tag is one field: two tags never read as one that joins them.
        let joined = LocalView::fiat("claim", None).in_v3(["ab"]).view_hash();

        // Assert
        assert_ne!(v2, untagged);
        assert_ne!(untagged, tagged);
        assert_eq!(reordered, sorted);
        assert_ne!(sorted, joined);
    }

    #[test]
    fn the_layout_tells_a_supporter_from_a_defeater_and_every_kind_apart() {
        // Arrange: the same text everywhere, in each place the layout has for
        // it.
        let v2 = |local: LocalView<'_>| local.view_hash();
        let hashes = [
            v2(LocalView::objective("claim", None, ["entry"])),
            v2(LocalView::objective("claim", None, [] as [&str; 0]).with_defeaters(["entry"])),
            v2(LocalView::structure("claim", None, ["entry"])),
            v2(LocalView::structure("claim", None, [] as [&str; 0]).with_defeaters(["entry"])),
            v2(LocalView::fiat("claim", None)),
            v2(LocalView::fiat("claim", None).with_defeaters(["entry"])),
            v2(LocalView::bind("claim", None, INTERFACE)),
            v2(LocalView::bind("claim", None, INTERFACE).with_defeaters(["entry"])),
        ];

        // Act
        let distinct: std::collections::HashSet<_> = hashes.iter().collect();

        // Assert
        assert_eq!(distinct.len(), hashes.len());
    }
}

//! Replays of the frozen golden vectors under `tests/golden/`, from the text
//! of one vector: the same replay for the native build and for the core
//! built as Wasm, which reads no file itself.
//!
//! Built with the feature `golden`, which only tests enable. Each replay
//! answers what the vector's recorded values are against what the core
//! computes, and names the first value that differs.
//!
//! The vectors and their native replays (`tests/golden_view_hash.rs`,
//! `tests/records.rs`, `tests/golden_policy.rs`) are what freeze the
//! layouts; these replays run the same checks wherever the core runs.

use std::collections::BTreeMap;

use serde::Deserialize;

use sha2::{Digest as _, Sha256};

use crate::hash::{ChildContract, ImageHash, InterfaceHash, ItemContract, LocalView};
use crate::normalize;
use crate::policy::{self, canonical};
use crate::record::Recorded;
use crate::source::SourceMap;
use crate::view::{Deadline, EvidenceKind, ItemKind, Mode, NodeComments, Property};

/// A vector of `tests/golden/hash/view/`: the
/// inputs of a local view, the normal form of its description, and its hash.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HashVector {
    kind: Kind,
    description: String,
    normalized: String,
    /// The tags of the node without `#`, in the order the block writes
    /// them: every vector has the key.
    tags: Vec<String>,
    #[serde(default)]
    supporters: Vec<Entry>,
    #[serde(default)]
    defeaters: Vec<Entry>,
    interface_hash: Option<String>,
    evidence: Option<Reference>,
    #[serde(default)]
    annotations: Annotations,
    #[serde(default)]
    comments: Comments,
    /// The item table of the node, in the order of the walk; a vector of a
    /// node that refers to no item has no `[[items]]`.
    #[serde(default)]
    items: Vec<ItemEntry>,
    /// The positions in the table the description refers to, in their
    /// order.
    #[serde(default)]
    references: Vec<usize>,
    view_hash: String,
}

/// One entry of the item table of a vector.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemEntry {
    kind: String,
    /// The display name, as written, and the body, after interpolation.
    name: String,
    body: String,
    comment: Option<String>,
    /// The text of a figure's file, whose bytes `image_hash` is the SHA-256
    /// of; both on a figure and neither on a term or a table.
    image: Option<String>,
    image_hash: Option<String>,
    #[serde(default)]
    references: Vec<usize>,
}

/// The item table a vector describes, as the hash reads it.
fn item_contracts(items: &[ItemEntry]) -> Result<Vec<ItemContract<'_>>, String> {
    items
        .iter()
        .map(|item| {
            let kind = match item.kind.as_str() {
                "term" => ItemKind::Term,
                "figure" => ItemKind::Figure,
                "table" => ItemKind::Table,
                other => return Err(format!("`{other}` is not a kind of item")),
            };
            let image = match (&item.image, &item.image_hash) {
                (None, None) => None,
                (Some(image), Some(recorded)) => {
                    let digest: [u8; 32] = Sha256::digest(image.as_bytes()).into();
                    let hash = ImageHash::from_bytes(digest);
                    if hash.to_string() != *recorded {
                        return Err(format!(
                            "the image of `{}` hashes to `{hash}`, not to the recorded `{recorded}`",
                            item.name
                        ));
                    }
                    Some(hash)
                }
                _ => {
                    return Err(
                        "an item vector records an image and its hash, or neither".to_owned()
                    );
                }
            };
            Ok(ItemContract {
                kind,
                name: &item.name,
                body: &item.body,
                comment: item.comment.as_deref().unwrap_or(""),
                image,
                references: item.references.clone(),
            })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    kind: String,
    reference: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    description: String,
    comment: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Comments {
    block: Option<String>,
    supporters: Option<String>,
    defeaters: Option<String>,
    test: Option<String>,
    veriq: Option<String>,
    until: Option<String>,
    promote: Option<String>,
}

impl Comments {
    fn node_comments(&self) -> NodeComments {
        let properties = [
            (Property::Supporters, &self.supporters),
            (Property::Defeaters, &self.defeaters),
            (Property::Test, &self.test),
            (Property::Veriq, &self.veriq),
            (Property::Until, &self.until),
            (Property::Promote, &self.promote),
        ]
        .into_iter()
        .filter_map(|(property, text)| Some((property, text.clone()?)))
        .collect::<BTreeMap<_, _>>();
        NodeComments {
            block: self.block.clone(),
            properties,
            ..NodeComments::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Objective,
    Structure,
    Bind,
    Fiat,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Annotations {
    until: Option<String>,
    promote: Option<String>,
}

impl Annotations {
    fn deadline(&self) -> Result<Option<Deadline>, String> {
        let Some(until) = &self.until else {
            return match self.promote {
                Some(_) => Err("`promote` requires `until`".to_owned()),
                None => Ok(None),
            };
        };
        let promote = match self.promote.as_deref() {
            None => None,
            Some("structure") => Some(Mode::Structure),
            Some("bind") => Some(Mode::Bind),
            Some(other) => return Err(format!("`{other}` is not a mode `promote:` names")),
        };
        Ok(Some(Deadline {
            until: until.clone(),
            promote,
        }))
    }
}

fn contracts(entries: &[Entry]) -> Vec<ChildContract<'_>> {
    entries
        .iter()
        .map(|entry| ChildContract {
            description: &entry.description,
            comment: entry.comment.as_deref().unwrap_or(""),
        })
        .collect()
}

/// The local view a vector describes, without its tags, which
/// `replay_view_hash` gives it.
fn local_view<'a>(
    vector: &'a HashVector,
    deadline: Option<&'a Deadline>,
    comments: &'a NodeComments,
) -> Result<LocalView<'a>, String> {
    let supporters = contracts(&vector.supporters);
    let local = match vector.kind {
        Kind::Objective => LocalView::objective(&vector.description, deadline, supporters),
        Kind::Structure => LocalView::structure(&vector.description, deadline, supporters),
        Kind::Fiat | Kind::Bind if !supporters.is_empty() => {
            return Err("a fiat or a bind takes no supporters".to_owned());
        }
        Kind::Fiat => LocalView::fiat(&vector.description, deadline),
        Kind::Bind => match (&vector.evidence, &vector.interface_hash) {
            (Some(evidence), None) => {
                let kind = match evidence.kind.as_str() {
                    "test" => EvidenceKind::Test,
                    "veriq" => EvidenceKind::Veriq,
                    other => return Err(format!("`{other}` is not a kind of evidence")),
                };
                LocalView::bind_without_evidence(
                    &vector.description,
                    deadline,
                    kind,
                    &evidence.reference,
                )
            }
            (None, Some(interface)) => {
                let interface: InterfaceHash = interface
                    .parse()
                    .map_err(|_| format!("`{interface}` is not a `sha256:<hex>` digest"))?;
                LocalView::bind(&vector.description, deadline, interface)
            }
            _ => {
                return Err(
                    "a bind vector records an interface hash or a reference, one of them"
                        .to_owned(),
                );
            }
        },
    };
    Ok(local
        .with_comments(comments)
        .with_defeaters(contracts(&vector.defeaters)))
}

/// Replays one vector of `tests/golden/hash/view/`, given as its text: the
/// description reduces to the recorded normal form, and the local view,
/// with the recorded tags, hashes to the recorded hash.
///
/// # Errors
///
/// Returns what does not hold, or why the text is not a vector.
pub fn replay_view_hash(text: &str) -> Result<(), String> {
    let vector: HashVector = toml::from_str(text).map_err(|error| error.to_string())?;
    let deadline = vector.annotations.deadline()?;
    let comments = vector.comments.node_comments();
    let local = local_view(&vector, deadline.as_ref(), &comments)?
        .with_tags(vector.tags.iter().map(String::as_str))
        .with_items(item_contracts(&vector.items)?, vector.references.clone())
        .map_err(|error| error.to_string())?;
    check_hash(&vector, &local)
}

/// That the description of `vector` reduces to the recorded normal form and
/// that `local`, the local view it describes, hashes to the recorded hash.
fn check_hash(vector: &HashVector, local: &LocalView<'_>) -> Result<(), String> {
    let normalized = normalize::description(&vector.description);
    if normalized != vector.normalized {
        return Err(format!(
            "the description normalizes to `{normalized}`, not to the recorded `{}`",
            vector.normalized
        ));
    }
    let hash = local.view_hash().to_string();
    if hash != vector.view_hash {
        return Err(format!(
            "the local view hashes to `{hash}`, not to the recorded `{}`",
            vector.view_hash
        ));
    }
    Ok(())
}

/// A vector of `tests/golden/record/version-3/`: a
/// stored line, its canonical bytes and its identifier.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordVector {
    line: String,
    canonical: String,
    id: String,
}

/// Replays one vector of `tests/golden/record/version-3/`, given as its text: the
/// line, a record on a node or on a part of the policy, reads, is written
/// back as it was stored, and reduces to the recorded canonical bytes and
/// identifier.
///
/// # Errors
///
/// Returns what does not hold, or why the text is not a vector.
pub fn replay_record(text: &str) -> Result<(), String> {
    let vector: RecordVector = toml::from_str(text).map_err(|error| error.to_string())?;
    let record = Recorded::from_line(&vector.line)
        .map_err(|error| format!("the line does not read: {error}"))?;
    let written = serde_json::to_string(&record).map_err(|error| error.to_string())?;
    let canonical = match &record {
        Recorded::Node(record) => record.canonical_bytes(),
        Recorded::Part(record) => record.canonical_bytes(),
    };
    check_record(&vector, &written, canonical, &record.id().to_string())
}

/// That a record read from the line of `vector` is written back as that
/// line, and that its canonical bytes and its identifier are the recorded
/// ones.
fn check_record(
    vector: &RecordVector,
    written: &str,
    canonical: Vec<u8>,
    id: &str,
) -> Result<(), String> {
    if written != vector.line {
        return Err(format!("the record is written back as `{written}`"));
    }
    let canonical = String::from_utf8(canonical).map_err(|error| error.to_string())?;
    if canonical != vector.canonical {
        return Err(format!("the canonical bytes are `{canonical}`"));
    }
    if id != vector.id {
        return Err(format!("the identifier is `{id}`"));
    }
    Ok(())
}

/// A vector of `tests/golden/policy/canonical/`: the text of a policy, its
/// canonical form, the hash of the version, and each part with its hash.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyVector {
    policy: String,
    canonical: String,
    version: String,
    parts: Vec<PolicyPart>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyPart {
    name: String,
    text: String,
    hash: String,
}

/// Replays one vector of `tests/golden/policy/canonical/`, given as its text: the
/// policy parses without an error, and reduces to the recorded canonical
/// form, the recorded hash of the version, and the recorded parts, in
/// order, each with its name, its text and its hash.
///
/// # Errors
///
/// Returns what does not hold, or why the text is not a vector.
pub fn replay_policy(text: &str) -> Result<(), String> {
    let vector: PolicyVector = toml::from_str(text).map_err(|error| error.to_string())?;
    let mut map = SourceMap::new();
    let file_id = map.add_file("policy.inkapolicy".into(), vector.policy.clone());
    let parse = policy::parse(file_id, &vector.policy);
    if !parse.errors.is_empty() {
        return Err(format!("the policy does not parse: {:?}", parse.errors));
    }
    let actual = canonical::canonical(&parse.policy);
    if actual.text != vector.canonical {
        return Err(format!("the canonical form is `{}`", actual.text));
    }
    let version = actual.version.to_string();
    if version != vector.version {
        return Err(format!(
            "the version hashes to `{version}`, not to the recorded `{}`",
            vector.version
        ));
    }
    let parts: Vec<PolicyPart> = actual
        .parts
        .iter()
        .map(|part| PolicyPart {
            name: part.name.clone(),
            text: part.text.clone(),
            hash: part.hash.to_string(),
        })
        .collect();
    if parts != vector.parts {
        return Err(format!("the parts are {parts:?}"));
    }
    Ok(())
}

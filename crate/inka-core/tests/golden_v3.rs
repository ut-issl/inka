//! Replays the frozen v3 hash vectors.
//!
//! The vectors under `tests/golden/hash/v3/` freeze the layout a project of
//! format 3 hashes under, as those under `tests/golden/hash/v2/` freeze the
//! layout of format 2 (see `golden_v2.rs`): every acceptance names a hash, so
//! a failure here is never fixed by updating a file. Either the change that
//! caused it is wrong, or the layout moves on as a parallel layout with its
//! own domain tags and its own vector directory.
//!
//! The recorded hashes were not produced by the code under test. They were
//! computed from the text of the specification ("Hashing (v3)") by a separate
//! program, so this test also holds the implementation to that text.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use inka_core::hash::{ChildContract, InterfaceHash, LocalView, StoredView};
use inka_core::normalize;
use inka_core::view::{Deadline, EvidenceKind, Mode, NodeComments, Property};
use serde::Deserialize;

mod common;
use common::golden_dir;

/// One frozen vector: the inputs, the normal form they reduce to, and the hash.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vector {
    kind: Kind,
    /// Rendered (post-interpolation) description, before normalization.
    description: String,
    /// What `description` normalizes to.
    normalized: String,
    /// The tags of the node without `#`, in the order the block writes them.
    tags: Vec<String>,
    /// The entries of `supporters:`, in declaration order.
    #[serde(default)]
    supporters: Vec<Entry>,
    /// The entries of `defeaters:`, in declaration order.
    #[serde(default)]
    defeaters: Vec<Entry>,
    /// The evidence interface hash; bind vectors only.
    interface_hash: Option<String>,
    /// The reference of evidence that is not imported, in place of an
    /// interface hash; bind vectors only.
    evidence: Option<Reference>,
    #[serde(default)]
    annotations: Annotations,
    #[serde(default)]
    comments: Comments,
    view_hash: String,
}

/// The reference of a bind's evidence: its kind and its string.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    kind: String,
    reference: String,
}

/// One list entry: the listed node's contract text and the comment on the
/// entry.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    description: String,
    comment: Option<String>,
}

/// The merged comment text on the node and on each of its properties, keyed
/// by the anchor names the v2 layout hashes.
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
    /// The mode `promote:` names, spelled as the DSL spells it.
    promote: Option<String>,
}

impl Annotations {
    fn deadline(&self) -> Option<Deadline> {
        let Some(until) = &self.until else {
            assert!(self.promote.is_none(), "`promote` requires `until`");
            return None;
        };
        Some(Deadline {
            until: until.clone(),
            promote: self.promote.as_deref().map(|mode| match mode {
                "structure" => Mode::Structure,
                "bind" => Mode::Bind,
                other => panic!("`{other}` is not a mode `promote:` names"),
            }),
        })
    }
}

/// Every `*.toml` under the vector directory, in sorted path order.
fn vector_files() -> Vec<PathBuf> {
    let dir = golden_dir().join("hash/v3");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{} should be readable: {error}", dir.display()))
        .map(|entry| entry.expect("a directory entry should be readable").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect();
    files.sort();
    files
}

fn read_vector(path: &Path) -> Vector {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{} should be readable: {error}", path.display()));
    toml::from_str(&text)
        .unwrap_or_else(|error| panic!("{} should be a valid vector: {error}", path.display()))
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

/// Rebuilds the local view a vector describes, in format 3.
fn local_view<'a>(
    vector: &'a Vector,
    deadline: Option<&'a Deadline>,
    comments: &'a NodeComments,
) -> LocalView<'a> {
    let supporters = contracts(&vector.supporters);
    let local = match vector.kind {
        Kind::Objective => LocalView::objective(&vector.description, deadline, supporters),
        Kind::Structure => LocalView::structure(&vector.description, deadline, supporters),
        Kind::Fiat | Kind::Bind => {
            assert!(
                supporters.is_empty(),
                "a fiat or a bind takes no supporters"
            );
            if vector.kind == Kind::Fiat {
                LocalView::fiat(&vector.description, deadline)
            } else if let Some(evidence) = &vector.evidence {
                assert!(
                    vector.interface_hash.is_none(),
                    "a bind vector records an interface hash or a reference, not both"
                );
                let kind = match evidence.kind.as_str() {
                    "test" => EvidenceKind::Test,
                    "veriq" => EvidenceKind::Veriq,
                    other => panic!("`{other}` is not a kind of evidence"),
                };
                LocalView::bind_without_evidence(
                    &vector.description,
                    deadline,
                    kind,
                    &evidence.reference,
                )
            } else {
                let interface: InterfaceHash = vector
                    .interface_hash
                    .as_deref()
                    .expect("a bind vector records an interface hash or a reference")
                    .parse()
                    .expect("a recorded interface hash should be a `sha256:<hex>` digest");
                LocalView::bind(&vector.description, deadline, interface)
            }
        }
    };
    local
        .with_comments(comments)
        .with_defeaters(contracts(&vector.defeaters))
        .with_tags(vector.tags.iter().map(String::as_str))
}

#[test]
fn every_recorded_vector_still_hashes_to_its_recorded_value() {
    let files = vector_files();
    assert!(
        !files.is_empty(),
        "the v3 layout should be frozen by vectors"
    );

    for path in &files {
        // Arrange
        let vector = read_vector(path);
        let name = path.display();

        // Act
        let deadline = vector.annotations.deadline();
        let comments = vector.comments.node_comments();
        let local = local_view(&vector, deadline.as_ref(), &comments);

        // Assert
        assert_eq!(
            normalize::description(&vector.description),
            vector.normalized,
            "{name}: the recorded normal form should still be the normal form"
        );
        assert_eq!(
            local.view_hash().to_string(),
            vector.view_hash,
            "{name}: the v3 layout is frozen — a parallel version is how it changes"
        );
    }
}

#[test]
fn the_stored_view_of_every_vector_hashes_to_its_recorded_value() {
    for path in &vector_files() {
        // Arrange
        let vector = read_vector(path);
        let name = path.display();
        let deadline = vector.annotations.deadline();
        let comments = vector.comments.node_comments();
        let local = local_view(&vector, deadline.as_ref(), &comments);

        // Act: through the form a view is stored in beside the records, and
        // back.
        let json = serde_json::to_string(&local.stored()).expect("a stored view serializes");
        let stored: StoredView = serde_json::from_str(&json).expect("a stored view reads back");

        // Assert
        assert_eq!(
            stored.view_hash().map(|hash| hash.to_string()),
            Ok(vector.view_hash.clone()),
            "{name}: a stored view of format 3 is hashed under v3"
        );
    }
}

#[test]
fn the_vector_set_covers_nodes_without_tags_and_tags_written_out_of_order() {
    // Arrange & Act
    let tags: Vec<Vec<String>> = vector_files()
        .iter()
        .map(|path| read_vector(path).tags)
        .collect();

    // Assert: the empty list is framed, and the sort is frozen.
    assert!(
        tags.iter().any(Vec::is_empty),
        "a vector without tags freezes the framing of the empty list"
    );
    assert!(
        tags.iter().any(|tags| tags.len() > 1 && !tags.is_sorted()),
        "a vector with tags out of order freezes their sort"
    );
}

#[test]
fn the_vector_set_covers_all_four_kinds_with_and_without_defeaters() {
    // Arrange & Act: what each recorded vector exercises.
    let mut covered = [[false; 2]; 4];
    for path in vector_files() {
        let vector = read_vector(&path);
        let kind = match vector.kind {
            Kind::Objective => 0,
            Kind::Structure => 1,
            Kind::Bind => 2,
            Kind::Fiat => 3,
        };
        covered[kind][usize::from(!vector.defeaters.is_empty())] = true;
    }

    // Assert: a kind with no vector has an unfrozen layout, and so has the
    // place of the defeater entries on a kind that never shows any.
    assert_eq!(
        covered, [[true; 2]; 4],
        "every hash kind needs a vector without defeaters and one with them"
    );
}

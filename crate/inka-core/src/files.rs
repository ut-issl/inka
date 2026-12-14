//! A project handed over as its files: the page and the decision of the
//! review computed from them, with every read and write left to the caller.
//!
//! The core built as Wasm runs in a browser, which has no disk the core can
//! reach. There the caller reads the project's files itself, hands them over
//! here, and writes back the files a decision wrote. The functions are the
//! pair the terminal and `inka serve` call — [`wire::page_with`] and
//! [`wire::decide_with`] — over an [`InMemory`] storage filled with the
//! files, so a project in memory is presented and decided on by the same
//! code as one on the disk.
//!
//! A path is relative to the project's directory, written with `/`, as
//! `inka.toml` or `argument/root.inka`. No history is read: the records are
//! not checked against commits here, as they are not when the project is in
//! no git repository.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::counting::Reviewing;
use crate::identity::{Device, Issuers};
use crate::queue::QueueChoice;
use crate::record::Timestamp;
use crate::storage::InMemory;
use crate::wire::{self, DecisionRequest, DecisionResponse, Page, Preview, PreviewRequest};

/// The directory the files are placed under in the storage. It is never
/// shown: no page or record names the project's directory.
const ROOT: &str = "project";

/// The files of a project, by their path relative to its directory.
pub type Files = BTreeMap<String, Vec<u8>>;

/// A path of [`Files`] that does not name a file inside the project.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is not a path inside the project, written with `/`")]
pub struct OutsidePath(pub String);

/// What a decision on [`Files`] gave: the answer a page reads, and the files
/// it wrote, each with its whole new content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decided {
    pub response: DecisionResponse,
    /// Every file the decision created or changed, by its path relative to
    /// the project's directory; empty when nothing was written.
    pub writes: Files,
}

/// The page of the project made of `files`, for `reviewer` when one is
/// given — a session that records unsigned under a name, or one that signs
/// under a certificate — with the queue as `choice` arranges it: what
/// [`wire::page_chosen`] gives for the same files on the disk.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn page(
    files: &Files,
    reviewer: Option<Reviewing<'_>>,
    issuers: &Issuers,
    choice: &QueueChoice,
) -> Result<Page, OutsidePath> {
    let storage = storage(files)?;
    Ok(wire::page_with(
        &storage,
        Path::new(ROOT),
        reviewer,
        issuers,
        choice,
    ))
}

/// A text written for a new block in the project made of `files`, as the
/// block would read: what [`wire::preview`] gives for the same files on the
/// disk.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn preview(files: &Files, request: &PreviewRequest) -> Result<Preview, OutsidePath> {
    let storage = storage(files)?;
    Ok(wire::preview_with(&storage, Path::new(ROOT), request))
}

/// The decision `request` asks of `approver` on the project made of
/// `files`, recorded at `timestamp`: what [`wire::decide`] writes for the
/// same files on the disk, with the files it wrote handed back instead.
///
/// With `device`, the decision is that of a session that signs under the
/// device's certificate. A device made by [`Device::certified`] holds no
/// key: its records are written with the key id and the certificate their
/// signature will carry and `sig` `-`, for the key to sign where it is
/// kept ([`Device::sign`]). Without one, they are written unsigned.
///
/// The key id is part of a record's id, and a decision that writes two
/// records, such as a release with the hold that replaces it, names the id of
/// one in the other: a record written unsigned and signed afterwards would
/// leave that name pointing at no record. So a session with a key gives its
/// device here, and only the signature is added afterwards.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn decide(
    files: &Files,
    approver: &str,
    request: DecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
) -> Result<Decided, OutsidePath> {
    let storage = storage(files)?;
    let before = storage.all();
    let response = wire::decide_with(
        &storage,
        Path::new(ROOT),
        approver,
        request,
        timestamp,
        issuers,
        device,
    );
    let writes = storage
        .all()
        .into_iter()
        .filter(|(path, content)| before.get(path) != Some(content))
        .filter_map(|(path, content)| Some((relative(&path)?, content)))
        .collect();
    Ok(Decided { response, writes })
}

/// An [`InMemory`] storage holding `files` under [`ROOT`].
fn storage(files: &Files) -> Result<InMemory, OutsidePath> {
    let storage = InMemory::new();
    for (path, content) in files {
        storage.put(placed(path)?, content.clone());
    }
    Ok(storage)
}

/// Where the file at `path` is placed in the storage: under [`ROOT`], one
/// component for each `/`-separated name, whatever the separator of the
/// platform.
fn placed(path: &str) -> Result<PathBuf, OutsidePath> {
    let outside = || OutsidePath(path.to_owned());
    let mut placed = PathBuf::from(ROOT);
    for name in path.split('/') {
        let mut components = Path::new(name).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(part)), None) if part == name => placed.push(part),
            _ => return Err(outside()),
        }
    }
    Ok(placed)
}

/// The path relative to the project's directory, written with `/`, of the
/// file the storage holds at `path`; `None` for one outside [`ROOT`], which
/// no write makes.
fn relative(path: &Path) -> Option<String> {
    let below = path.strip_prefix(ROOT).ok()?;
    let names: Option<Vec<&str>> = below
        .components()
        .map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    Some(names?.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_inside_the_project_is_placed_under_the_root_and_named_back() {
        let placed = placed("argument/root.inka").expect("inside");
        assert_eq!(placed, Path::new(ROOT).join("argument").join("root.inka"));
        assert_eq!(relative(&placed).as_deref(), Some("argument/root.inka"));
    }

    #[test]
    fn a_path_that_leaves_the_project_or_is_not_relative_is_refused() {
        for path in [
            "",
            "/inka.toml",
            "../inka.toml",
            "argument/../../x",
            "./inka.toml",
            "argument//root.inka",
            "argument/",
        ] {
            assert_eq!(placed(path), Err(OutsidePath(path.to_owned())), "{path}");
        }
    }
}

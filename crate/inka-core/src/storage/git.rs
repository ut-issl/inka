//! The git history of a working tree, read by running `git`.
//!
//! Only objects are read: the commit `HEAD` names, the commits it names as
//! its parents, and the files those hold under one directory; and, for the
//! commit that added each line of a file, the commits before `HEAD` that
//! `git blame` reads. The index is not looked at, nothing is written, and
//! nothing is fetched: an object that is not in the repository is not read,
//! whatever could deliver it.
//!
//! The repository is the one the project directory is in. Git is run there,
//! and never in a directory of the project that may be a link to somewhere
//! else; the variables of the environment that point git at another
//! repository are not passed on.
//!
//! Every command is one of git's plumbing, whose output does not follow the
//! user's configuration or language, but for `git blame`, whose
//! `--porcelain` output is made for programs as well, and which is told to
//! pass over no commit whatever the configuration names. Paths are kept as
//! the bytes git gives:
//! a path the platform cannot hold makes the history unreadable, and is not
//! passed over.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;

use super::{AddedLine, Committed, Ends, Parent, RangeError, Step, Tree, Unread};

/// The variables that select a repository, or a part of one, whatever
/// directory git runs in: those `git rev-parse --local-env-vars` lists, but
/// for the ones that only carry configuration, and the namespace of the
/// refs. A history read with one of them set would be another repository's.
///
/// With them, the ceiling of the search for a repository, which hides the
/// repository of a project below its top when it names that top; and the
/// ways to read a path other than letter for letter, which git refuses
/// beside the one this module asks for.
const SELECTING: [&str; 17] = [
    "GIT_CEILING_DIRECTORIES",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_GRAFT_FILE",
    "GIT_SHALLOW_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_NO_REPLACE_OBJECTS",
];

/// The files at or under each of `paths`, paths inside the project at
/// `project`, in `HEAD` and in each of its parents: what
/// [`super::ReadText::committed`] returns for a working tree.
pub(super) fn committed(project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
    let place = Place::of(project, paths)?;
    // A repository without a commit has nothing to compare.
    match place.head()? {
        Some(head) => place.step(&head, Unread::Head),
        None => Ok(Committed::default()),
    }
}

/// The files `commit` holds under `dir`, a directory inside the project at
/// `project`: what [`super::ReadText::files_at`] returns for a working tree.
pub(super) fn files_at(
    project: &Path,
    dir: &Path,
    commit: &str,
) -> Result<BTreeMap<PathBuf, Vec<u8>>, Unread> {
    let place = Place::of(project, &[dir])?;
    // What follows `--end-of-options` is a revision, whatever it starts
    // with.
    let named = format!("{commit}^{{commit}}");
    let resolved = place.git(&[
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("--end-of-options"),
        OsStr::new(&named),
    ])?;
    if !resolved.status.success() {
        return Err(Unread::Earlier);
    }
    let commit = text(&resolved.stdout);
    let mut listed = place.listed(&commit).map_err(|error| match error {
        Unread::Parent => Unread::Earlier,
        other => other,
    })?;
    // The files under the directory: what the commit holds as a file at
    // the path of the directory itself is not one of them, and is not
    // read.
    (listed.files).retain(|path, _| place.spots.iter().all(|spot| *path != spot.dir));
    let blobs: BTreeSet<&str> = listed.files.values().map(String::as_str).collect();
    let contents = place.contents(&blobs)?;
    let mut files = BTreeMap::new();
    for (path, blob) in &listed.files {
        match contents.get(blob.as_str()) {
            Some(Some(content)) => {
                files.insert(path.clone(), content.clone());
            }
            _ => return Err(Unread::Earlier),
        }
    }
    Ok(files)
}

/// What `commit` holds at or under each of `paths`, paths inside the
/// project at `project`: what [`super::ReadText::tree_at`] returns for a
/// working tree.
pub(super) fn tree_at(project: &Path, paths: &[&Path], commit: &str) -> Result<Tree, Unread> {
    tree_within(project, paths, commit, None).map(|(tree, _)| tree)
}

/// What `commit` holds at each of `paths`, each taken as one file, with the
/// content of no file longer than `limit` bytes read: what
/// [`super::ReadText::tree_at_within`] returns for a working tree. What is
/// at each path is asked of git first, without entering a directory, then
/// the size of each file, and the content only of those within the limit.
pub(super) fn tree_at_within(
    project: &Path,
    paths: &[&Path],
    commit: &str,
    limit: usize,
) -> Result<Tree, Unread> {
    tree_within(project, paths, commit, Some(limit)).map(|(tree, _)| tree)
}

/// What `commit` holds at or under each of `paths`, with the content of no
/// file longer than `limit` read when one is given, and how many objects
/// git was asked the content of.
fn tree_within(
    project: &Path,
    paths: &[&Path],
    commit: &str,
    limit: Option<usize>,
) -> Result<(Tree, usize), Unread> {
    let place = Place::of(project, paths)?;
    // What follows `--end-of-options` is a revision, whatever it starts
    // with.
    let named = format!("{commit}^{{commit}}");
    let resolved = place.git(&[
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("--end-of-options"),
        OsStr::new(&named),
    ])?;
    if !resolved.status.success() {
        return Err(Unread::Earlier);
    }
    let commit = text(&resolved.stdout);
    // Within a limit each path is one file: what is under a directory is
    // not listed, and so not read.
    let listed = place
        .listed_as(&commit, limit.is_none())
        .map_err(|error| match error {
            Unread::Parent => Unread::Earlier,
            other => other,
        })?;
    let mut blobs: BTreeSet<&str> = listed.files.values().map(String::as_str).collect();
    // The objects that are too long to be read: their size is asked, and
    // their content is not.
    let mut long: BTreeSet<&str> = BTreeSet::new();
    if let Some(limit) = limit {
        for (blob, size) in place.sizes(&blobs)? {
            // One that is not in the repository is found so below.
            if size.is_some_and(|size| size > limit) {
                long.insert(blob);
            }
        }
        blobs.retain(|blob| !long.contains(blob));
    }
    let contents = place.contents(&blobs)?;
    let mut files = BTreeMap::new();
    let mut too_long = BTreeSet::new();
    for (path, blob) in &listed.files {
        if long.contains(blob.as_str()) {
            too_long.insert(path.clone());
            continue;
        }
        // A file that is listed and not in the repository, as in a partial
        // clone, is not one the commit does not hold.
        match contents.get(blob.as_str()) {
            Some(Some(content)) => {
                files.insert(path.clone(), content.clone());
            }
            _ => return Err(Unread::Earlier),
        }
    }
    let tree = Tree {
        files,
        links: listed.links,
        submodules: listed.submodules,
        too_long,
        directories: listed.directories,
    };
    Ok((tree, blobs.len()))
}

/// The commits after `since` up to `HEAD` that change something at or under
/// one of `paths`, paths inside the project at `project`, oldest first, each
/// with its parents: what [`super::ReadText::committed_since`] returns for a
/// working tree.
pub(super) fn committed_since(
    project: &Path,
    paths: &[&Path],
    since: &str,
    each: &mut dyn FnMut(Step),
) -> Result<Ends, RangeError> {
    let place = Place::of(project, paths)?;
    let head = place.head()?.ok_or(RangeError::NoCommit)?;
    // What follows `--end-of-options` is a revision, whatever it starts
    // with.
    let from = format!("{since}^{{commit}}");
    let named = place.git(&[
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("--end-of-options"),
        OsStr::new(&from),
    ])?;
    if !named.status.success() {
        return Err(RangeError::NoCommit);
    }
    let since = text(&named.stdout);
    let ancestor = place.git(&[
        OsStr::new("merge-base"),
        OsStr::new("--is-ancestor"),
        OsStr::new(&since),
        OsStr::new(&head),
    ])?;
    match ancestor.status.code() {
        Some(0) => {}
        Some(1) => return Err(RangeError::NotAnAncestor),
        // `since` is a commit that can be read: it is `HEAD` that is not.
        _ => return Err(Unread::Head.into()),
    }

    // Every commit of the range has its parents in the repository, whether
    // it changes something under the directory or not. A clone that is cut
    // short inside the range lacks commits that may have removed records,
    // and the commits listed below would not show it.
    let range = format!("{since}..{head}");
    let whole = place.git(&[OsStr::new("rev-list"), OsStr::new(&range)])?;
    if !whole.status.success() {
        return Err(Unread::Head.into());
    }
    let whole = String::from_utf8_lossy(&whole.stdout);
    let whole: Vec<&str> = whole.lines().collect();
    if let Some(cut) = place.first_without_a_parent(&whole)? {
        return Err(RangeError::Commit(place.short(cut)?));
    }

    // Every commit of the range that differs from one of its parents at
    // one of the paths: a merge that drops what one side added is the same
    // as its other parent, and must be seen. With no path, no commit does.
    let mut listing = vec![
        OsStr::new("rev-list"),
        OsStr::new("--topo-order"),
        OsStr::new("--reverse"),
        OsStr::new("--full-history"),
        OsStr::new(&range),
        OsStr::new("--"),
    ];
    // From the project directory, where git runs.
    listing.extend(place.spots.iter().map(|spot| spot.inside.as_os_str()));
    let listed = if place.spots.is_empty() {
        Vec::new()
    } else {
        let listed = place.git(&listing)?;
        if !listed.status.success() {
            return Err(Unread::Head.into());
        }
        listed.stdout
    };
    for commit in String::from_utf8_lossy(&listed).lines() {
        let id = place.short(commit)?;
        let committed = place
            .step(commit, Unread::Parent)
            .map_err(|error| match error {
                Unread::Parent | Unread::Head => RangeError::Commit(id.clone()),
                other => other.into(),
            })?;
        each(Step { id, committed });
    }
    Ok(Ends {
        since: place.short(&since)?,
        since_commit: since,
        head: place.short(&head)?,
        head_commit: head,
    })
}

/// The lines of `file`, a path inside the project at `project`, as `HEAD`
/// holds it, each with the commit that added it: what
/// [`super::ReadText::added_lines`] returns for a working tree.
pub(super) fn added_lines(project: &Path, file: &Path) -> Result<Vec<AddedLine>, Unread> {
    // The file is named as a directory would be: its path from the top of
    // the repository, and a final `/` that is taken off again.
    let place = Place::of(project, &[file])?;
    let spot = &place.spots[0];
    let Some(head) = place.head()? else {
        return Ok(Vec::new());
    };
    let at = os_of(&spot.tree[..spot.tree.len() - 1])?;
    // What `HEAD` holds at the path: a file of its own, or nothing to give.
    let listed = place.git(&[
        OsStr::new("ls-tree"),
        OsStr::new("-z"),
        OsStr::new("--full-tree"),
        OsStr::new(&head),
        OsStr::new("--"),
        &at,
    ])?;
    if !listed.status.success() {
        return Err(Unread::Head);
    }
    let regular = listed
        .stdout
        .split(|&byte| byte == 0)
        .any(|entry| entry.starts_with(b"100644 blob ") || entry.starts_with(b"100755 blob "));
    if !regular {
        return Ok(Vec::new());
    }
    let blamed = place.git(&[
        OsStr::new("blame"),
        OsStr::new("--porcelain"),
        // A commit without a parent added what it has: it is not the edge
        // of what was looked at.
        OsStr::new("--root"),
        // Every commit is looked at, whatever the configuration asks to
        // pass over.
        OsStr::new("--ignore-revs-file"),
        OsStr::new(""),
        // The lines as they are stored, and not as a driver the
        // configuration names would show them: it is those that are
        // compared, and nothing is run but git.
        OsStr::new("--no-textconv"),
        OsStr::new(&head),
        OsStr::new("--"),
        // From the project directory, where git runs: the path of `blame`
        // is not read from the top of the repository.
        spot.inside.as_os_str(),
    ])?;
    if !blamed.status.success() {
        return Err(Unread::Earlier);
    }
    let lines = porcelain(&blamed.stdout).ok_or(Unread::Earlier)?;
    // A shallow clone gives a commit at its edge no parent, so that it seems
    // to have added every line it holds: a commit named here whose parents
    // are not all in the repository may not be the one that added the line.
    let named: BTreeSet<&str> = lines.iter().map(|(commit, _)| *commit).collect();
    let named: Vec<&str> = named.into_iter().collect();
    if place.first_without_a_parent(&named)?.is_some() {
        return Err(Unread::Earlier);
    }
    let mut short = BTreeMap::new();
    for commit in named {
        short.insert(commit, place.short(commit).map_err(|_| Unread::Earlier)?);
    }
    Ok(lines
        .into_iter()
        .map(|(commit, line)| AddedLine {
            line: line.to_vec(),
            commit: short[commit].clone(),
        })
        .collect())
}

/// The lines `git blame --porcelain` gave, in order, each with the full id
/// of its commit; none when the output is not in that form.
///
/// Each line is a header that starts with the id, the lines that describe
/// the commit the first time it is named, and the line itself after a tab.
fn porcelain(output: &[u8]) -> Option<Vec<(&str, &[u8])>> {
    let mut lines = Vec::new();
    let mut commit = None;
    let output = output.strip_suffix(b"\n").unwrap_or(output);
    if output.is_empty() {
        return Some(lines);
    }
    for row in output.split(|&byte| byte == b'\n') {
        if let Some(line) = row.strip_prefix(b"\t") {
            lines.push((commit.take()?, line));
        } else if commit.is_none() {
            let id = row.split(|&byte| byte == b' ').next()?;
            let id = std::str::from_utf8(id).ok()?;
            if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            commit = Some(id);
        }
    }
    commit.is_none().then_some(lines)
}

/// Where the history is read: a project directory, and the paths inside it
/// that are asked for.
struct Place {
    /// The project directory, where git runs.
    project: PathBuf,
    /// The paths that are asked for, each once.
    spots: Vec<Spot>,
}

/// One path inside the project: a directory, with everything under it, or
/// one file.
struct Spot {
    /// The path as the core names it: the project directory joined with
    /// the path inside it.
    dir: PathBuf,
    /// The path from the top of the repository, as git writes one: with
    /// `/`, and a final `/`.
    tree: Vec<u8>,
    /// The path from the project directory.
    inside: PathBuf,
}

impl Place {
    fn of(project: &Path, paths: &[&Path]) -> Result<Self, Unread> {
        // An empty path is the current directory, as everywhere in the core.
        let project = if project.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            project.to_owned()
        };
        // Git is not what is missing when the directory is.
        if !project.is_dir() {
            return Err(Unread::NoRepository);
        }
        // Where the project is in its repository, with `/` and a final `/`,
        // or empty at the top; an error outside a working tree.
        let shown = run(
            &project,
            &[OsStr::new("rev-parse"), OsStr::new("--show-prefix")],
        )?;
        if !shown.status.success() {
            return Err(Unread::NoRepository);
        }
        let prefix = line(&shown.stdout);
        let mut spots: Vec<Spot> = Vec::new();
        for path in paths {
            let mut tree = prefix.to_vec();
            for name in path.components() {
                let Component::Normal(name) = name else {
                    return Err(Unread::Path);
                };
                tree.extend_from_slice(&bytes_of(name)?);
                tree.push(b'/');
            }
            // The project directory itself is not a path inside it.
            if tree.is_empty() {
                return Err(Unread::Path);
            }
            if spots.iter().all(|spot| spot.tree != tree) {
                spots.push(Spot {
                    dir: project.join(path),
                    inside: (*path).to_owned(),
                    tree,
                });
            }
        }
        Ok(Self { project, spots })
    }

    fn git(&self, arguments: &[&OsStr]) -> Result<Output, Unread> {
        run(&self.project, arguments)
    }

    /// The commit `HEAD` names; none when the branch has no commit yet.
    ///
    /// The name is resolved without reading the commit: a `HEAD` that names
    /// a commit that cannot be read is not a branch without commits.
    fn head(&self) -> Result<Option<String>, Unread> {
        let named = self.git(&[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("--quiet"),
            OsStr::new("HEAD"),
        ])?;
        if named.status.success() {
            return Ok(Some(text(&named.stdout)));
        }
        // No commit is named. That is a branch yet to be born when `HEAD` is
        // a symbolic ref to a branch that is not there; anything else is a
        // `HEAD` that cannot be read.
        let branch = self.git(&[
            OsStr::new("symbolic-ref"),
            OsStr::new("--quiet"),
            OsStr::new("HEAD"),
        ])?;
        if !branch.status.success() {
            return Err(Unread::Head);
        }
        let there = self.git(&[
            OsStr::new("show-ref"),
            OsStr::new("--verify"),
            OsStr::new("--quiet"),
            OsStr::new(&text(&branch.stdout)),
        ])?;
        if there.status.success() {
            Err(Unread::Head)
        } else {
            Ok(None)
        }
    }

    /// The short id of `commit`.
    fn short(&self, commit: &str) -> Result<String, Unread> {
        let short = self.git(&[
            OsStr::new("rev-parse"),
            OsStr::new("--short"),
            OsStr::new(commit),
        ])?;
        if short.status.success() {
            Ok(text(&short.stdout))
        } else {
            Err(Unread::Parent)
        }
    }

    /// What `commit` and each of its parents hold at the paths.
    /// `unread` is the reason to give when `commit` itself cannot be read.
    fn step(&self, commit: &str, unread: Unread) -> Result<Committed, Unread> {
        // The commit as it is stored names its parents whether they are in
        // the repository or not, which the listing of a shallow clone does
        // not.
        let stored = self.git(&[
            OsStr::new("cat-file"),
            OsStr::new("commit"),
            OsStr::new(commit),
        ])?;
        if !stored.status.success() {
            return Err(unread);
        }
        let parents = parents_of(&stored.stdout);

        let head_files = self.listed(commit).map_err(|error| match error {
            Unread::Parent => unread,
            other => other,
        })?;
        let mut parent_files = Vec::new();
        for parent in &parents {
            parent_files.push(self.listed(parent)?);
        }
        let blobs: BTreeSet<&str> = parent_files
            .iter()
            .chain([&head_files])
            .flat_map(|listed| listed.files.values().map(String::as_str))
            .collect();
        let contents = self.contents(&blobs)?;
        // A file that is listed and not there is said of the commit that
        // lists it: of this one first, which may have no parent at all.
        let lacking = |listed: &Listed| {
            listed
                .files
                .values()
                .any(|blob| contents.get(blob.as_str()).is_none_or(Option::is_none))
        };
        if lacking(&head_files) {
            return Err(unread);
        }
        if parent_files.iter().any(lacking) {
            return Err(Unread::Parent);
        }
        let mut ids = Vec::new();
        for parent in &parents {
            ids.push(self.short(parent)?);
        }
        let id = self.short(commit).map_err(|_| unread)?;

        let files = |listed: &Listed| -> BTreeMap<PathBuf, Vec<u8>> {
            listed
                .files
                .iter()
                .filter_map(|(path, blob)| {
                    Some((path.clone(), contents.get(blob.as_str())?.clone()?))
                })
                .collect()
        };
        Ok(Committed {
            id,
            full_id: commit.to_owned(),
            head: files(&head_files),
            links: head_files.links.clone(),
            submodules: head_files.submodules.clone(),
            parents: ids
                .into_iter()
                .zip(&parents)
                .zip(&parent_files)
                .map(|((id, full_id), listed)| Parent {
                    id,
                    full_id: full_id.clone(),
                    files: files(listed),
                    links: listed.links.clone(),
                    submodules: listed.submodules.clone(),
                })
                .collect(),
        })
    }

    /// What `commit` holds at the paths and under them: each file by the
    /// path the core forms for it, with the id of its content, and the paths
    /// that are symbolic links or submodules.
    ///
    /// A link is not among the files: what a commit holds of it is where it
    /// leads, not the content read through it. A path that is asked for may
    /// itself be one. Neither is a submodule, of which a commit holds the
    /// id of a commit of another repository: it is not read.
    fn listed(&self, commit: &str) -> Result<Listed, Unread> {
        self.listed_as(commit, true)
    }

    /// [`Place::listed`] when `under`, and otherwise what `commit` holds at
    /// the paths themselves, each taken as one file: a path that is a
    /// directory is named as one, and nothing under it is listed.
    fn listed_as(&self, commit: &str, under: bool) -> Result<Listed, Unread> {
        let mut listed = Listed::default();
        // Git lists a whole commit when it is given no path: nothing is
        // listed. The commit must be there all the same, as it must be to
        // be listed: a name resolves whether the object is there or not,
        // and a parent a shallow clone lacks is not one that holds nothing.
        if self.spots.is_empty() {
            let tree = format!("{commit}^{{tree}}");
            let there = self.git(&[OsStr::new("cat-file"), OsStr::new("-e"), OsStr::new(&tree)])?;
            return if there.status.success() {
                Ok(listed)
            } else {
                Err(Unread::Parent)
            };
        }
        // Without the final `/`, a path names the directory and what is
        // under it, or whatever else the commit has there.
        // Without `-r`, a directory is listed as itself, and not entered.
        let mut arguments = vec![OsString::from("ls-tree")];
        if under {
            arguments.push(OsString::from("-r"));
        }
        arguments.extend([
            OsString::from("-z"),
            OsString::from("--full-tree"),
            OsString::from(commit),
            OsString::from("--"),
        ]);
        for spot in &self.spots {
            arguments.push(os_of(&spot.tree[..spot.tree.len() - 1])?);
        }
        let arguments: Vec<&OsStr> = arguments.iter().map(OsString::as_os_str).collect();
        let output = self.git(&arguments)?;
        if !output.status.success() {
            return Err(Unread::Parent);
        }
        for entry in output.stdout.split(|&byte| byte == 0) {
            if entry.is_empty() {
                continue;
            }
            // `<mode> <type> <id>`, a tab, and the path from the top.
            let tab = entry
                .iter()
                .position(|&byte| byte == b'\t')
                .ok_or(Unread::Parent)?;
            let described = String::from_utf8_lossy(&entry[..tab]);
            let mut fields = described.split(' ');
            let (Some(mode), Some(kind), Some(blob)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Err(Unread::Parent);
            };
            // A submodule is a commit of another repository: it is named,
            // and nothing of it is read.
            let submodule = kind == "commit";
            let directory = kind == "tree";
            if kind != "blob" && !submodule && !directory {
                continue;
            }
            let named = &entry[tab + 1..];
            // Every path that was asked for and has the entry at it or
            // under it: the same file is given once, by one path.
            let mut found = false;
            for spot in &self.spots {
                let at = &spot.tree[..spot.tree.len() - 1];
                let mut path = spot.dir.clone();
                if named != at {
                    let Some(below) = named.strip_prefix(spot.tree.as_slice()) else {
                        continue;
                    };
                    for name in below.split(|&byte| byte == b'/') {
                        path.push(os_of(name)?);
                    }
                }
                found = true;
                if directory {
                    listed.directories.insert(path);
                } else if submodule {
                    listed.submodules.insert(path);
                } else if mode == "120000" {
                    listed.links.insert(path);
                } else {
                    listed.files.insert(path, blob.to_owned());
                }
            }
            if !found {
                return Err(Unread::Parent);
            }
        }
        Ok(listed)
    }

    /// The content of each of `blobs`, read by one command; none for one
    /// that is not in the repository.
    fn contents<'b>(
        &self,
        blobs: &BTreeSet<&'b str>,
    ) -> Result<BTreeMap<&'b str, Option<Vec<u8>>>, Unread> {
        self.objects(blobs, "blob")
    }

    /// The size of each of `ids`, asked of git by one command that reads
    /// the content of none; none for an object that is not in the
    /// repository.
    fn sizes<'b>(
        &self,
        ids: &BTreeSet<&'b str>,
    ) -> Result<BTreeMap<&'b str, Option<usize>>, Unread> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let answered = self.batch("--batch-check", ids)?;
        let answered = String::from_utf8_lossy(&answered);
        let mut sizes = BTreeMap::new();
        // `<id> <type> <size>`, or `<id> missing`, one line for each.
        for (id, line) in ids.iter().zip(answered.lines()) {
            let described = line
                .strip_prefix(*id)
                .and_then(|described| described.strip_prefix(' '))
                .ok_or(Unread::Parent)?;
            let size = if described == "missing" {
                None
            } else {
                let size = described
                    .rsplit(' ')
                    .next()
                    .and_then(|size| size.parse().ok())
                    .ok_or(Unread::Parent)?;
                Some(size)
            };
            sizes.insert(*id, size);
        }
        if sizes.len() == ids.len() {
            Ok(sizes)
        } else {
            Err(Unread::Parent)
        }
    }

    /// The first of `commits` that names a parent the repository does not
    /// have; none when every parent of every one of them is there.
    ///
    /// The parents are those the commits name as they are stored: a shallow
    /// clone lists a commit at its edge without them.
    fn first_without_a_parent<'c>(&self, commits: &[&'c str]) -> Result<Option<&'c str>, Unread> {
        let stored = self.objects(&commits.iter().copied().collect(), "commit")?;
        let mut parents: Vec<(&str, Vec<String>)> = Vec::new();
        for commit in commits {
            // A commit of the range that is itself not there is cut as well.
            let Some(Some(stored)) = stored.get(commit) else {
                return Ok(Some(*commit));
            };
            parents.push((*commit, parents_of(stored)));
        }
        let named: BTreeSet<&str> = parents
            .iter()
            .flat_map(|(_, parents)| parents.iter().map(String::as_str))
            .collect();
        if named.is_empty() {
            return Ok(None);
        }
        // `<id> <type> <size>` for an object that is there, `<id> missing`
        // for one that is not.
        let answered = self.batch("--batch-check", &named)?;
        let there: BTreeSet<&str> = std::str::from_utf8(&answered)
            .map_err(|_| Unread::Parent)?
            .lines()
            .filter(|line| !line.ends_with(" missing"))
            .filter_map(|line| line.split(' ').next())
            .collect();
        Ok(parents
            .iter()
            .find(|(_, parents)| {
                parents
                    .iter()
                    .any(|parent| !there.contains(parent.as_str()))
            })
            .map(|(commit, _)| *commit))
    }

    /// The content of each of `ids`, objects of `kind`, read by one command;
    /// none for one that is not in the repository.
    fn objects<'b>(
        &self,
        ids: &BTreeSet<&'b str>,
        kind: &str,
    ) -> Result<BTreeMap<&'b str, Option<Vec<u8>>>, Unread> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let answered = self.batch("--batch", ids)?;
        let mut contents = BTreeMap::new();
        let mut rest: &[u8] = &answered;
        for id in ids {
            // `<id> <type> <size>`, the content, and a line feed; or
            // `<id> missing`.
            let end = rest
                .iter()
                .position(|&byte| byte == b'\n')
                .ok_or(Unread::Parent)?;
            let header = String::from_utf8_lossy(&rest[..end]);
            let described = header
                .strip_prefix(*id)
                .and_then(|described| described.strip_prefix(' '))
                .ok_or(Unread::Parent)?;
            if described == "missing" {
                contents.insert(*id, None);
                rest = &rest[end + 1..];
                continue;
            }
            let size: usize = described
                .strip_prefix(kind)
                .and_then(|described| described.strip_prefix(' '))
                .and_then(|size| size.parse().ok())
                .ok_or(Unread::Parent)?;
            let content = rest.get(end + 1..end + 1 + size).ok_or(Unread::Parent)?;
            contents.insert(*id, Some(content.to_owned()));
            rest = rest.get(end + 2 + size..).ok_or(Unread::Parent)?;
        }
        Ok(contents)
    }

    /// What `git cat-file <mode>` answers when it is asked for each of
    /// `ids` in turn.
    fn batch(&self, mode: &str, ids: &BTreeSet<&str>) -> Result<Vec<u8>, Unread> {
        let mut child = command(&self.project, &[OsStr::new("cat-file"), OsStr::new(mode)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Unread::NoGit)?;
        let mut asked = child.stdin.take().expect("the input is piped");
        let ids: String = ids.iter().flat_map(|id| [id, "\n"]).collect();
        // Written beside the read: git answers while it is still being
        // asked.
        let asking = thread::spawn(move || -> io::Result<()> {
            asked.write_all(ids.as_bytes())?;
            asked.flush()
        });
        let output = child.wait_with_output().map_err(|_| Unread::Parent)?;
        let asked = asking.join();
        if !output.status.success() || !matches!(asked, Ok(Ok(()))) {
            return Err(Unread::Parent);
        }
        Ok(output.stdout)
    }
}

/// What a commit holds at the paths asked for and under them.
#[derive(Default)]
struct Listed {
    /// Each file, with the id of its content.
    files: BTreeMap<PathBuf, String>,
    /// The paths that are symbolic links.
    links: BTreeSet<PathBuf>,
    /// The paths that are submodules.
    submodules: BTreeSet<PathBuf>,
    /// The paths asked for that are directories, when what is under a
    /// directory was not listed.
    directories: BTreeSet<PathBuf>,
}

/// Runs git in `directory` and waits for it.
fn run(directory: &Path, arguments: &[&OsStr]) -> Result<Output, Unread> {
    command(directory, arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| Unread::NoGit)
}

fn command(directory: &Path, arguments: &[&OsStr]) -> Command {
    let mut command = Command::new("git");
    command.current_dir(directory).args(arguments);
    for name in SELECTING {
        command.env_remove(name);
    }
    command
        // A path is a path, whatever characters it has.
        .env("GIT_LITERAL_PATHSPECS", "1")
        // Nothing is fetched: eval reads no network.
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        // An object is read as it is stored, whatever stands in for it.
        .env("GIT_NO_REPLACE_OBJECTS", "1");
    command
}

/// What a command printed on one line, without the end of the line.
fn line(output: &[u8]) -> &[u8] {
    let output = output.strip_suffix(b"\n").unwrap_or(output);
    output.strip_suffix(b"\r").unwrap_or(output)
}

/// A line a command printed that is an id or the name of a ref.
fn text(output: &[u8]) -> String {
    String::from_utf8_lossy(line(output)).into_owned()
}

/// The bytes git writes for a name of a path.
#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
fn bytes_of(name: &OsStr) -> Result<Vec<u8>, Unread> {
    use std::os::unix::ffi::OsStrExt as _;
    Ok(name.as_bytes().to_vec())
}

/// The bytes git writes for a name of a path: UTF-8 where a name is not
/// bytes.
#[cfg(not(unix))]
fn bytes_of(name: &OsStr) -> Result<Vec<u8>, Unread> {
    name.to_str()
        .map(|name| name.as_bytes().to_vec())
        .ok_or(Unread::Path)
}

/// The name of a path that git wrote as `bytes`.
#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
fn os_of(bytes: &[u8]) -> Result<OsString, Unread> {
    use std::os::unix::ffi::OsStringExt as _;
    Ok(OsString::from_vec(bytes.to_vec()))
}

/// The name of a path that git wrote as `bytes`, which are UTF-8 where a
/// name is not bytes.
#[cfg(not(unix))]
fn os_of(bytes: &[u8]) -> Result<OsString, Unread> {
    String::from_utf8(bytes.to_vec())
        .map(OsString::from)
        .map_err(|_| Unread::Path)
}

/// The parents a stored commit names, in its order.
fn parents_of(commit: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(commit)
        .lines()
        // The header ends at the first empty line; the message follows.
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.strip_prefix("parent "))
        .map(|id| id.trim().to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::{Unread, committed, files_at, porcelain};

    /// Runs git in `directory`, with nothing of the user's configuration.
    fn git(directory: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.current_dir(directory).args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ]);
        for name in super::SELECTING {
            command.env_remove(name);
        }
        let output = command
            .args(arguments)
            .env("GIT_CONFIG_GLOBAL", directory.join("no-config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn with_no_path_a_parent_that_is_not_in_the_repository_is_still_not_read() {
        // Arrange: two commits, in a full clone and in one of depth 1,
        // whose HEAD names a parent the clone does not have.
        let root = tempfile::tempdir().expect("a directory");
        let root = root.path();
        git(root, &["init", "--quiet", "repo"]);
        let repo = root.join("repo");
        std::fs::write(repo.join("inka.toml"), "one\n").expect("the file writes");
        git(&repo, &["add", "inka.toml"]);
        git(&repo, &["commit", "--quiet", "-m", "one"]);
        std::fs::write(repo.join("inka.toml"), "two\n").expect("the file writes");
        git(&repo, &["commit", "--quiet", "-am", "two"]);
        git(root, &["clone", "--quiet", "--no-local", "repo", "full"]);
        git(
            root,
            &[
                "clone",
                "--quiet",
                "--no-local",
                "--depth",
                "1",
                "repo",
                "shallow",
            ],
        );

        // Act: no path is asked for, and then one.
        let full = committed(&root.join("full"), &[]);
        let shallow = committed(&root.join("shallow"), &[]);
        let with_a_path = committed(&root.join("shallow"), &[Path::new("inka.toml")]);

        // Assert: nothing is held where every commit is there, with the
        // parent named; a parent that is not there is not read, with a
        // path or without.
        let full = full.expect("the history is read");
        assert!(full.head.is_empty() && full.links.is_empty());
        assert_eq!(full.parents.len(), 1);
        assert!(full.parents[0].files.is_empty() && full.parents[0].links.is_empty());
        assert_eq!(shallow, Err(Unread::Parent));
        assert_eq!(with_a_path, Err(Unread::Parent));
    }

    #[test]
    fn a_file_at_the_path_of_a_directory_is_not_one_of_the_files_under_it() {
        // Arrange: a commit that holds a file where the directory of the
        // records goes, and a commit that holds a file under it.
        let root = tempfile::tempdir().expect("a directory");
        let repo = root.path().join("repo");
        git(root.path(), &["init", "--quiet", "repo"]);
        std::fs::write(repo.join("records"), "no directory\n").expect("the file writes");
        git(&repo, &["add", "records"]);
        git(&repo, &["commit", "--quiet", "-m", "a file"]);
        git(&repo, &["rm", "--quiet", "records"]);
        std::fs::create_dir(repo.join("records")).expect("the directory creates");
        std::fs::write(repo.join("records/alice.jsonl"), "one\n").expect("the file writes");
        git(&repo, &["add", "records"]);
        git(&repo, &["commit", "--quiet", "-m", "a directory"]);
        let records = Path::new("records");

        // Act
        let of_the_file = files_at(&repo, records, "HEAD~1");
        let of_the_directory = files_at(&repo, records, "HEAD");
        let committed = committed(&repo, &[records]).expect("the history is read");

        // Assert: no file is under a path that is a file. A path that is
        // asked of `HEAD` and its parents names one file as well as a
        // directory, and the file is given there.
        assert_eq!(of_the_file, Ok(std::collections::BTreeMap::new()));
        let under: Vec<_> = of_the_directory
            .expect("the commit is read")
            .into_keys()
            .collect();
        assert_eq!(under, [repo.join("records/alice.jsonl")]);
        assert_eq!(
            committed.parents[0].files.get(&repo.join("records")),
            Some(&b"no directory\n".to_vec())
        );
    }

    /// The history of a repository, read with short ids of 7 characters
    /// at the first reading and of 12 at every later one: `core.abbrev`
    /// is set before each.
    struct Abbreviating {
        readings: std::cell::Cell<usize>,
    }

    impl crate::storage::ReadText for Abbreviating {
        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            std::fs::read(path)
        }

        fn list(&self, _: &Path) -> std::io::Result<Vec<crate::storage::Entry>> {
            Ok(Vec::new())
        }

        fn committed(
            &self,
            project: &Path,
            paths: &[&Path],
        ) -> Result<crate::storage::Committed, Unread> {
            let reading = self.readings.replace(self.readings.get() + 1);
            let length = if reading == 0 { "7" } else { "12" };
            git(project, &["config", "core.abbrev", length]);
            committed(project, paths)
        }
    }

    #[test]
    fn a_short_id_of_another_length_at_a_later_reading_is_of_the_same_commit() {
        // Arrange: two commits of a project whose manifest
        // names a policy file, so that the check reads the history again
        // for the manifests and for the policy files.
        let root = tempfile::tempdir().expect("a directory");
        let repo = root.path().join("repo");
        git(root.path(), &["init", "--quiet", "repo"]);
        let manifest = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
                        [policy]\nfile = \"project.inkapolicy\"\n";
        std::fs::write(repo.join("inka.toml"), manifest).expect("the file writes");
        std::fs::write(repo.join("project.inkapolicy"), "").expect("the file writes");
        std::fs::create_dir(repo.join("records")).expect("the directory creates");
        std::fs::write(repo.join("records/alice.jsonl"), "one\n").expect("the file writes");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "--quiet", "-m", "one"]);
        std::fs::write(repo.join("records/alice.jsonl"), "one\ntwo\n").expect("the file writes");
        git(&repo, &["commit", "--quiet", "-am", "two"]);
        let records = Path::new("records");

        // Act: two readings by themselves, and the check, which makes
        // three.
        let reader = Abbreviating {
            readings: std::cell::Cell::new(0),
        };
        let first = crate::storage::ReadText::committed(&reader, &repo, &[records])
            .expect("the history is read");
        let second = crate::storage::ReadText::committed(&reader, &repo, &[records])
            .expect("the history is read");
        let ends = super::committed_since(&repo, &[records], "HEAD~1", &mut |_| {})
            .expect("the range is read");
        reader.readings.set(0);
        let issuers = crate::identity::Issuers::default();
        let checked = crate::history::check(&repo, &reader, &issuers);

        // Assert: the short ids are others, of the commit and of its
        // parent, and the full ids are the same; the check puts its
        // readings together, and does not take the history for one that
        // moved.
        assert_eq!((first.id.len(), second.id.len()), (7, 12));
        assert_eq!(first.full_id.len(), 40);
        assert_eq!(first.full_id, second.full_id);
        assert!(second.full_id.starts_with(&second.id));
        let (before, after) = (&first.parents[0], &second.parents[0]);
        assert_eq!((before.id.len(), after.id.len()), (7, 12));
        assert_eq!(before.full_id, after.full_id);
        assert!(after.full_id.starts_with(&after.id));
        assert_eq!(
            (&ends.since_commit, &ends.head_commit),
            (&after.full_id, &second.full_id)
        );
        assert_eq!((&ends.since, &ends.head), (&after.id, &second.id));
        assert!(checked.is_ok(), "{checked:?}");
        assert_eq!(reader.readings.get(), 3);
    }

    #[test]
    fn the_porcelain_of_blame_gives_each_line_with_its_commit() {
        // Arrange: a commit described the first time it is named, and not
        // the second; a line with a tab and a carriage return in it.
        let output = b"aaaa 1 1 2\nauthor x\nsummary first\nfilename f\n\tone\n\
                       aaaa 2 2\n\tt\two\r\n\
                       bbbb 1 3 1\nauthor y\nboundary\nfilename f\n\tthree\n";

        // Act / Assert
        assert_eq!(
            porcelain(output),
            Some(vec![
                ("aaaa", &b"one"[..]),
                ("aaaa", &b"t\two\r"[..]),
                ("bbbb", &b"three"[..]),
            ])
        );
        assert_eq!(porcelain(b""), Some(Vec::new()));
    }

    #[test]
    fn what_is_not_the_porcelain_of_blame_is_none() {
        assert_eq!(porcelain(b"fatal: no such path\n"), None);
        assert_eq!(porcelain(b"aaaa 1 1 1\nauthor x\n"), None);
    }

    #[test]
    fn a_file_longer_than_the_limit_is_named_and_its_content_is_not_asked_of_git() {
        // Arrange: a commit with an argument file, a small image and a
        // large one.
        let root = tempfile::tempdir().expect("a directory");
        let repo = root.path();
        git(repo, &["init", "--quiet"]);
        std::fs::create_dir_all(repo.join("figures")).expect("the directory is made");
        std::fs::create_dir_all(repo.join("argument")).expect("the directory is made");
        std::fs::write(repo.join("argument/a.inka"), "fiat a {}\n").expect("the file writes");
        std::fs::write(repo.join("figures/small.svg"), "<svg/>").expect("the file writes");
        std::fs::write(repo.join("figures/large.png"), vec![7u8; 4096]).expect("the file writes");
        git(repo, &["add", "."]);
        git(repo, &["commit", "--quiet", "-m", "one"]);
        let paths = [
            Path::new("figures/small.svg"),
            Path::new("figures/large.png"),
        ];

        // Act: within a limit between the two, at the length of the large
        // one, and without a limit.
        let (within, read_within) =
            super::tree_within(repo, &paths, "HEAD", Some(100)).expect("the commit is read");
        let (at_the_length, read_at_the_length) =
            super::tree_within(repo, &paths, "HEAD", Some(4096)).expect("the commit is read");
        let (whole, read_whole) =
            super::tree_within(repo, &paths, "HEAD", None).expect("the commit is read");
        let through_the_interface = super::tree_at_within(repo, &paths, "HEAD", 100);

        // Assert: the long file is named, is not among the files, and git
        // was asked for the content of the small one alone.
        let small = repo.join("figures/small.svg");
        let large = repo.join("figures/large.png");
        assert_eq!(read_within, 1);
        assert_eq!(within.files.keys().collect::<Vec<_>>(), [&small]);
        assert_eq!(within.files[&small], b"<svg/>");
        assert_eq!(within.too_long.iter().collect::<Vec<_>>(), [&large]);
        // A file of exactly the limit is read.
        assert_eq!(read_at_the_length, 2);
        assert!(at_the_length.too_long.is_empty());
        assert_eq!(at_the_length.files[&large].len(), 4096);
        // Without a limit, as before.
        assert_eq!(read_whole, 2);
        assert!(whole.too_long.is_empty());
        assert_eq!(through_the_interface, Ok(within));
    }

    #[test]
    fn a_path_that_is_a_directory_is_named_as_one_and_nothing_under_it_is_read() {
        // Arrange: a commit that holds a directory where a figure names a
        // file, with a small and a large file under it, beside a file.
        let root = tempfile::tempdir().expect("a directory");
        let repo = root.path();
        git(repo, &["init", "--quiet"]);
        std::fs::create_dir_all(repo.join("pics.png/deeper")).expect("the directory is made");
        std::fs::write(repo.join("pics.png/small.svg"), "<svg/>").expect("the file writes");
        std::fs::write(repo.join("pics.png/deeper/large.png"), vec![7u8; 4096])
            .expect("the file writes");
        std::fs::write(repo.join("one.svg"), "<svg/>").expect("the file writes");
        git(repo, &["add", "."]);
        git(repo, &["commit", "--quiet", "-m", "one"]);
        let paths = [
            Path::new("pics.png"),
            Path::new("one.svg"),
            Path::new("none.png"),
        ];

        // Act: within a limit, each path is one file; without one, a path
        // names what is under it too.
        let (within, read_within) =
            super::tree_within(repo, &paths, "HEAD", Some(100)).expect("the commit is read");
        let (only_the_directory, read_of_the_directory) =
            super::tree_within(repo, &paths[..1], "HEAD", Some(100)).expect("the commit is read");
        let (whole, read_whole) =
            super::tree_within(repo, &paths, "HEAD", None).expect("the commit is read");

        // Assert: the directory is named, no file under it is given, named
        // as too long, or asked of git; the file beside it is read, and the
        // path the commit holds nothing at is nowhere.
        let directory = repo.join("pics.png");
        assert_eq!(within.directories.iter().collect::<Vec<_>>(), [&directory]);
        assert_eq!(
            within.files.keys().collect::<Vec<_>>(),
            [&repo.join("one.svg")]
        );
        assert!(within.too_long.is_empty());
        assert_eq!(read_within, 1);
        assert_eq!(read_of_the_directory, 0);
        assert!(only_the_directory.files.is_empty() && only_the_directory.too_long.is_empty());
        // Without a limit, as before: the files under the directory.
        assert_eq!(read_whole, 2);
        assert!(whole.directories.is_empty());
        assert_eq!(whole.files.len(), 3);
    }
}

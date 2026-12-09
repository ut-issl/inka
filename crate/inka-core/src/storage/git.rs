//! The git history of a working tree, read by running `git`.
//!
//! Only objects are read: the commit `HEAD` names, the commits it names as
//! its parents, and the files those hold under one directory. The index is
//! not looked at, nothing is written, and nothing is fetched: an object that
//! is not in the repository is not read, whatever could deliver it.
//!
//! Every command is one of git's plumbing, whose output does not follow the
//! user's configuration or language.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;

use super::{Committed, Parent, Unread};

/// The files under `dir` in `HEAD` and in each of its parents: what
/// [`super::ReadText::committed`] returns for a working tree.
pub(super) fn committed(dir: &Path) -> Result<Committed, Unread> {
    let (base, below) = existing(dir);
    // Where `base` is in its repository, with `/` and a final `/`, or empty
    // at the top; an error outside a working tree.
    let prefix = text(&run(&base, &["rev-parse", "--show-prefix"])?).ok_or(Unread::NoRepository)?;
    let mut tree = prefix;
    for name in &below {
        tree.push_str(name);
        tree.push('/');
    }

    // A repository without a commit has nothing to compare.
    let Some(head) = text(&run(
        &base,
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
    )?) else {
        return Ok(Committed::default());
    };
    // The commit as it is stored names its parents whether they are in the
    // repository or not, which the listing of a shallow clone does not.
    let commit = run(&base, &["cat-file", "commit", &head])?;
    if !commit.status.success() {
        return Err(Unread::Parent);
    }
    let parents = parents_of(&commit.stdout);

    let head_files = listed(&base, &head, &tree)?;
    let mut parent_files = Vec::new();
    for parent in &parents {
        parent_files.push(listed(&base, parent, &tree)?);
    }
    let blobs: BTreeSet<&str> = parent_files
        .iter()
        .chain([&head_files])
        .flat_map(|files| files.values().map(String::as_str))
        .collect();
    let contents = contents(&base, &blobs)?;
    let ids = short_ids(&base, &parents)?;

    let files = |listed: &BTreeMap<String, String>| -> BTreeMap<PathBuf, Vec<u8>> {
        listed
            .iter()
            .filter_map(|(path, blob)| {
                let below = path.strip_prefix(&tree)?;
                let path = below
                    .split('/')
                    .fold(dir.to_owned(), |path, name| path.join(name));
                Some((path, contents.get(blob.as_str())?.clone()))
            })
            .collect()
    };
    Ok(Committed {
        head: files(&head_files),
        parents: ids
            .into_iter()
            .zip(&parent_files)
            .map(|(id, listed)| Parent {
                id,
                files: files(listed),
            })
            .collect(),
    })
}

/// The nearest directory at or above `dir` that is there, to run git in, and
/// the names from it down to `dir`. A directory a parent commit holds may be
/// gone from the working tree.
fn existing(dir: &Path) -> (PathBuf, Vec<String>) {
    let mut base = dir.to_owned();
    let mut below = Vec::new();
    while !base.is_dir() {
        let Some(name) = base.file_name() else {
            break;
        };
        below.push(name.to_string_lossy().into_owned());
        if !base.pop() {
            break;
        }
    }
    if base.as_os_str().is_empty() {
        base.push(".");
    }
    below.reverse();
    (base, below)
}

/// Runs git in `directory` and waits for it.
fn run(directory: &Path, arguments: &[&str]) -> Result<Output, Unread> {
    command(directory, arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| Unread::NoGit)
}

fn command(directory: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(directory)
        .args(arguments)
        // A path is a path, whatever characters it has.
        .env("GIT_LITERAL_PATHSPECS", "1")
        // Nothing is fetched: eval reads no network.
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

/// What a command that succeeded printed, without the end of its line.
fn text(output: &Output) -> Option<String> {
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\n', '\r'])
            .to_owned()
    })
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

/// The files `commit` holds under `tree`, a path from the top of the
/// repository: each path, from the top too, with the id of its content.
///
/// A symbolic link is left out: what a commit holds of it is where it leads,
/// not the content read through it.
fn listed(base: &Path, commit: &str, tree: &str) -> Result<BTreeMap<String, String>, Unread> {
    let output = run(
        base,
        &["ls-tree", "-r", "-z", "--full-tree", commit, "--", tree],
    )?;
    if !output.status.success() {
        return Err(Unread::Parent);
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter_map(|entry| {
            let (described, path) = entry.split_once('\t')?;
            let mut fields = described.split(' ');
            let (mode, kind, blob) = (fields.next()?, fields.next()?, fields.next()?);
            (kind == "blob" && mode != "120000").then(|| (path.to_owned(), blob.to_owned()))
        })
        .collect())
}

/// The short id of each of `commits`: one command each, since git gives the
/// short form of one revision at a time.
fn short_ids(base: &Path, commits: &[String]) -> Result<Vec<String>, Unread> {
    commits
        .iter()
        .map(|commit| text(&run(base, &["rev-parse", "--short", commit])?).ok_or(Unread::Parent))
        .collect()
}

/// The content of each of `blobs`, read by one command.
fn contents<'b>(
    base: &Path,
    blobs: &BTreeSet<&'b str>,
) -> Result<BTreeMap<&'b str, Vec<u8>>, Unread> {
    if blobs.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut child = command(base, &["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Unread::NoGit)?;
    let mut asked = child.stdin.take().expect("the input is piped");
    let ids: String = blobs.iter().flat_map(|blob| [blob, "\n"]).collect();
    // Written beside the read: git answers while it is still being asked.
    let asking = thread::spawn(move || -> io::Result<()> {
        asked.write_all(ids.as_bytes())?;
        asked.flush()
    });
    let output = child.wait_with_output().map_err(|_| Unread::Parent)?;
    let asked = asking.join();
    if !output.status.success() || !matches!(asked, Ok(Ok(()))) {
        return Err(Unread::Parent);
    }

    let mut contents = BTreeMap::new();
    let mut rest: &[u8] = &output.stdout;
    for blob in blobs {
        // `<id> <type> <size>`, the content, and a line feed.
        let end = rest
            .iter()
            .position(|&byte| byte == b'\n')
            .ok_or(Unread::Parent)?;
        let header = String::from_utf8_lossy(&rest[..end]);
        let size: usize = header
            .strip_prefix(*blob)
            .and_then(|described| described.strip_prefix(" blob "))
            .and_then(|size| size.parse().ok())
            .ok_or(Unread::Parent)?;
        let content = rest.get(end + 1..end + 1 + size).ok_or(Unread::Parent)?;
        contents.insert(*blob, content.to_owned());
        rest = rest.get(end + 2 + size..).ok_or(Unread::Parent)?;
    }
    Ok(contents)
}

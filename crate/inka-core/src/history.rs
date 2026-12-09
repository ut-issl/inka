//! The check of the records of a project of format 2 against the history.
//!
//! A record line, once it is in a commit, is never changed or removed, and
//! neither is a stored view. Nothing in the file can show that its last line
//! was deleted; the history can. So what each parent commit of `HEAD` holds
//! under the records directory is held against `HEAD` and against the
//! working tree:
//!
//! - every line of a record file of a parent must be present, in the same
//!   order, in the file `HEAD` has and in the file of the working tree. Lines
//!   added between them are allowed — two branches that appended to one file
//!   merge that way — so the lines of the parent are a subsequence of the
//!   file's, not a prefix of it. A file that is gone has none of its lines;
//! - every stored view of a parent must be there with the same bytes.
//!
//! A line is compared as bytes, without the line feed that ends it and
//! nothing else: a carriage return is part of the line. What no commit holds
//! is not looked at, and neither is the index.
//!
//! The history is read through the storage interface
//! ([`ReadText::committed`]); this module only compares.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::records::VIEWS_DIR;
use crate::storage::{ReadText, Unread};

/// One thing a parent commit holds that is not as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// The file, by the path the core forms for it.
    pub path: PathBuf,
    /// What of the file it is.
    pub what: What,
    /// The short id of the parent commit that holds it.
    pub parent: String,
    /// Whether `HEAD` lacks it.
    pub from_head: bool,
    /// Whether the working tree lacks it.
    pub from_working_tree: bool,
}

/// What a parent commit holds that is not as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum What {
    /// A line of a record file, by its number in the parent's file, from 1.
    Line(usize),
    /// A stored view: the file is gone, or its bytes differ.
    View,
}

impl fmt::Display for Missing {
    /// The path, the line number in the parent, and the parent: never the
    /// text of the line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        let parent = &self.parent;
        match self.what {
            What::Line(line) => {
                let places = match (self.from_head, self.from_working_tree) {
                    (true, true) => "from HEAD and from the working tree",
                    (true, false) => "from HEAD",
                    _ => "from the working tree",
                };
                write!(
                    f,
                    "{path}: line {line} of parent commit {parent} is missing {places}"
                )
            }
            What::View => {
                let places = match (self.from_head, self.from_working_tree) {
                    (true, true) => "in HEAD and in the working tree",
                    (true, false) => "in HEAD",
                    _ => "in the working tree",
                };
                write!(
                    f,
                    "{path}: the stored view of parent commit {parent} is removed or changed {places}"
                )
            }
        }
    }
}

/// Holds what each parent commit of `HEAD` has under `records_dir`, the
/// records directory of a project of format 2, against `HEAD` and against the
/// working tree, both read through `reader`.
///
/// Returns everything that is missing, in the order of the files, then of
/// the lines, then of the parents; nothing when the check holds. A `HEAD`
/// without a parent, and a history without a commit, have nothing to compare.
///
/// A file of the working tree that cannot be read counts as gone.
///
/// # Errors
///
/// Returns the reason the history cannot be read; the check is then not
/// made.
pub fn check(records_dir: &Path, reader: &dyn ReadText) -> Result<Vec<Missing>, Unread> {
    let committed = reader.committed(records_dir)?;
    let mut missing = Vec::new();
    for (order, parent) in committed.parents.iter().enumerate() {
        for (path, before) in &parent.files {
            let Some(kind) = kind_of(records_dir, path) else {
                continue;
            };
            let head = committed.head.get(path).map(Vec::as_slice);
            let tree = reader.read(path).ok();
            let tree = tree.as_deref();
            let found: Vec<(What, bool, bool)> = match kind {
                Kind::Records => {
                    let before = lines(before);
                    let from_head = lost(&before, &lines(head.unwrap_or_default()));
                    let from_tree = lost(&before, &lines(tree.unwrap_or_default()));
                    (0..before.len())
                        .filter(|index| from_head[*index] || from_tree[*index])
                        .map(|index| (What::Line(index + 1), from_head[index], from_tree[index]))
                        .collect()
                }
                Kind::View => {
                    let from_head = head != Some(before);
                    let from_tree = tree != Some(before);
                    if from_head || from_tree {
                        vec![(What::View, from_head, from_tree)]
                    } else {
                        Vec::new()
                    }
                }
            };
            missing.extend(found.into_iter().map(|(what, from_head, from_tree)| {
                (
                    order,
                    Missing {
                        path: path.clone(),
                        what,
                        parent: parent.id.clone(),
                        from_head,
                        from_working_tree: from_tree,
                    },
                )
            }));
        }
    }
    missing.sort_by(|(left_order, left), (right_order, right)| {
        (&left.path, left.what, left_order).cmp(&(&right.path, right.what, right_order))
    });
    Ok(missing.into_iter().map(|(_, missing)| missing).collect())
}

/// What a file under the records directory is to the check.
enum Kind {
    /// One approver's records: a file directly in the directory, named
    /// `<approver>.jsonl`.
    Records,
    /// A stored view: any file under the directory of the views.
    View,
}

fn kind_of(records_dir: &Path, path: &Path) -> Option<Kind> {
    let below = path.strip_prefix(records_dir).ok()?;
    let mut names = below.components();
    let first = names.next()?;
    if names.next().is_none() {
        (below
            .extension()
            .is_some_and(|extension| extension == "jsonl"))
        .then_some(Kind::Records)
    } else {
        (first.as_os_str() == VIEWS_DIR).then_some(Kind::View)
    }
}

/// The lines of a record file, as they are read from it: a final line feed
/// ends the last line and does not start an empty one.
fn lines(content: &[u8]) -> Vec<&[u8]> {
    if content.is_empty() {
        return Vec::new();
    }
    content
        .strip_suffix(b"\n")
        .unwrap_or(content)
        .split(|&byte| byte == b'\n')
        .collect()
}

/// Two equal lines, one of the old file and one of the file now, and the
/// pair before it in the longest run of pairs that ends with it.
struct Pair {
    before: usize,
    now: usize,
    previous: Option<usize>,
}

/// For each line of `before`, whether it is lost in `now`: outside a longest
/// run of lines the two have in common in the same order, so that as few
/// lines as can be are named.
fn lost(before: &[&[u8]], now: &[&[u8]]) -> Vec<bool> {
    // Appending leaves the old lines first, which is almost every file.
    let same = before
        .iter()
        .zip(now)
        .take_while(|(before, now)| before == now)
        .count();
    let mut lost = vec![false; before.len()];
    if same == before.len() {
        return lost;
    }

    let mut places: HashMap<&[u8], Vec<usize>> = HashMap::new();
    for (index, line) in now.iter().enumerate().skip(same) {
        places.entry(line).or_default().push(index);
    }
    // Every pair of equal lines, the places of one old line from the last
    // to the first: a longest run of pairs whose places rise is a longest
    // common subsequence, and takes an old line once at most.
    let mut pairs: Vec<Pair> = Vec::new();
    // For each length of a run, the pair that ends the one with the lowest
    // place.
    let mut ends: Vec<usize> = Vec::new();
    for (index, line) in before.iter().enumerate().skip(same) {
        for &place in places.get(line).into_iter().flatten().rev() {
            let length = ends.partition_point(|&end| pairs[end].now < place);
            let previous = length.checked_sub(1).map(|shorter| ends[shorter]);
            pairs.push(Pair {
                before: index,
                now: place,
                previous,
            });
            if length == ends.len() {
                ends.push(pairs.len() - 1);
            } else {
                ends[length] = pairs.len() - 1;
            }
        }
    }
    for slot in &mut lost[same..] {
        *slot = true;
    }
    let mut kept = ends.last().copied();
    while let Some(pair) = kept {
        lost[pairs[pair].before] = false;
        kept = pairs[pair].previous;
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::BTreeMap;

    use crate::storage::{Committed, InMemory, Parent};

    const ALICE: &str = "project/records/alice.jsonl";
    const VIEW: &str = "project/records/views/ab.json";

    fn files(files: &[(&str, &str)]) -> BTreeMap<PathBuf, Vec<u8>> {
        files
            .iter()
            .map(|(path, content)| (PathBuf::from(path), content.as_bytes().to_vec()))
            .collect()
    }

    fn parent(id: &str, held: &[(&str, &str)]) -> Parent {
        Parent {
            id: id.to_owned(),
            files: files(held),
        }
    }

    /// A project whose `HEAD` holds `head`, whose working tree holds `tree`,
    /// and whose history has `parents`.
    fn project(parents: Vec<Parent>, head: &[(&str, &str)], tree: &[(&str, &str)]) -> InMemory {
        let storage = InMemory::new();
        for (path, content) in tree {
            storage.put(*path, *content);
        }
        storage.set_history(Ok(Committed {
            head: files(head),
            parents,
        }));
        storage
    }

    fn checked(storage: &InMemory) -> Vec<String> {
        check(Path::new("project/records"), storage)
            .expect("the history is read")
            .iter()
            .map(|missing| missing.to_string().replace('\\', "/"))
            .collect()
    }

    fn lost_of(before: &[&str], now: &[&str]) -> Vec<usize> {
        let before: Vec<&[u8]> = before.iter().map(|line| line.as_bytes()).collect();
        let now: Vec<&[u8]> = now.iter().map(|line| line.as_bytes()).collect();
        lost(&before, &now)
            .into_iter()
            .enumerate()
            .filter_map(|(index, lost)| lost.then_some(index))
            .collect()
    }

    #[test]
    fn lines_appended_after_or_added_between_the_old_ones_lose_none() {
        assert_eq!(lost_of(&["a", "b"], &["a", "b"]), [] as [usize; 0]);
        assert_eq!(lost_of(&["a", "b"], &["a", "b", "c"]), [] as [usize; 0]);
        assert_eq!(
            lost_of(&["a", "b"], &["x", "a", "y", "b", "z"]),
            [] as [usize; 0]
        );
        assert_eq!(lost_of(&[], &["a"]), [] as [usize; 0]);
    }

    #[test]
    fn a_line_that_is_removed_or_rewritten_is_lost_and_the_others_are_not() {
        assert_eq!(lost_of(&["a", "b", "c"], &["a", "c"]), [1]);
        assert_eq!(lost_of(&["a", "b", "c"], &["a", "B", "c"]), [1]);
        assert_eq!(lost_of(&["a", "b", "c"], &["a", "b"]), [2]);
        assert_eq!(lost_of(&["a", "b", "c"], &[]), [0, 1, 2]);
    }

    #[test]
    fn a_line_that_moved_is_the_one_lost_and_not_the_lines_it_passed() {
        // `a` went from the first place to the last: the three it passed
        // are still in their order.
        assert_eq!(lost_of(&["a", "b", "c", "d"], &["b", "c", "d", "a"]), [0]);
        // Two lines swapped: one of them is out of order, whichever.
        assert_eq!(lost_of(&["a", "b"], &["b", "a"]).len(), 1);
    }

    #[test]
    fn a_line_that_was_there_twice_must_be_there_twice() {
        assert_eq!(lost_of(&["a", "a", "b"], &["a", "b"]).len(), 1);
        assert_eq!(
            lost_of(&["a", "a", "b"], &["a", "x", "a", "b"]),
            [] as [usize; 0]
        );
        assert_eq!(
            lost_of(&["a", "b", "a"], &["a", "a", "a", "b", "a"]),
            [] as [usize; 0]
        );
    }

    #[test]
    fn a_carriage_return_is_part_of_a_line() {
        // Arrange: the working tree has the lines with CR LF.
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo\n")])],
            &[(ALICE, "one\ntwo\n")],
            &[(ALICE, "one\r\ntwo\r\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                "project/records/alice.jsonl: line 1 of parent commit 1111111 is missing from the \
                 working tree",
                "project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from the \
                 working tree",
            ]
        );
    }

    #[test]
    fn a_last_line_without_a_line_feed_is_the_same_line() {
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo")])],
            &[(ALICE, "one\ntwo\nthree\n")],
            &[(ALICE, "one\ntwo\nthree\nfour\n")],
        );

        assert_eq!(checked(&storage), [] as [&str; 0]);
    }

    #[test]
    fn a_line_is_named_with_where_it_is_missing() {
        // Arrange: line 1 is gone from the commit and back in the working
        // tree; line 2 is gone from both; line 3 from the working tree only.
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo\nthree\n")])],
            &[(ALICE, "three\n")],
            &[(ALICE, "one\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                "project/records/alice.jsonl: line 1 of parent commit 1111111 is missing from HEAD",
                "project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from HEAD \
                 and from the working tree",
                "project/records/alice.jsonl: line 3 of parent commit 1111111 is missing from the \
                 working tree",
            ]
        );
    }

    #[test]
    fn a_record_file_that_is_gone_has_every_line_missing() {
        let storage = project(
            vec![parent("1111111", &[(ALICE, "one\ntwo\n")])],
            &[],
            &[("project/records/alicia.jsonl", "one\ntwo\n")],
        );

        assert_eq!(
            checked(&storage),
            [
                "project/records/alice.jsonl: line 1 of parent commit 1111111 is missing from HEAD \
                 and from the working tree",
                "project/records/alice.jsonl: line 2 of parent commit 1111111 is missing from HEAD \
                 and from the working tree",
            ]
        );
    }

    #[test]
    fn a_stored_view_that_is_removed_or_changed_is_named_by_its_path_and_the_parent() {
        // Arrange: one view changed in the working tree, one removed from
        // the commit and the working tree, one as it was.
        let storage = project(
            vec![parent(
                "1111111",
                &[
                    (VIEW, "{}\n"),
                    ("project/records/views/cd.json", "{}\n"),
                    ("project/records/views/ef.json", "{}\n"),
                ],
            )],
            &[(VIEW, "{}\n"), ("project/records/views/ef.json", "{}\n")],
            &[(VIEW, "{ }\n"), ("project/records/views/ef.json", "{}\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                "project/records/views/ab.json: the stored view of parent commit 1111111 is \
                 removed or changed in the working tree",
                "project/records/views/cd.json: the stored view of parent commit 1111111 is \
                 removed or changed in HEAD and in the working tree",
            ]
        );
    }

    #[test]
    fn every_parent_of_a_merge_is_compared() {
        // Arrange: the merge kept the first parent's file and dropped the
        // line the second parent had added.
        let storage = project(
            vec![
                parent("1111111", &[(ALICE, "one\n")]),
                parent("2222222", &[(ALICE, "one\ntwo\n")]),
            ],
            &[(ALICE, "one\n")],
            &[(ALICE, "one\n")],
        );

        // Act / Assert
        assert_eq!(
            checked(&storage),
            [
                "project/records/alice.jsonl: line 2 of parent commit 2222222 is missing from HEAD \
              and from the working tree"
            ]
        );
    }

    #[test]
    fn a_merge_that_keeps_the_lines_of_both_parents_holds() {
        let storage = project(
            vec![
                parent("1111111", &[(ALICE, "one\ntwo\n")]),
                parent("2222222", &[(ALICE, "one\nthree\n")]),
            ],
            &[(ALICE, "one\ntwo\nthree\n")],
            &[(ALICE, "one\ntwo\nthree\n")],
        );

        assert_eq!(checked(&storage), [] as [&str; 0]);
    }

    #[test]
    fn the_missing_are_listed_by_file_then_line_then_parent() {
        let storage = project(
            vec![
                parent(
                    "1111111",
                    &[("project/records/bob.jsonl", "b1\n"), (ALICE, "a1\na2\n")],
                ),
                parent("2222222", &[(ALICE, "a1\n"), (VIEW, "{}\n")]),
            ],
            &[],
            &[],
        );

        let listed: Vec<String> = checked(&storage)
            .iter()
            .map(|line| {
                let (path, rest) = line.split_once(": ").expect("a path and a sentence");
                let words: Vec<&str> = rest.split(' ').collect();
                let parent = words[words
                    .iter()
                    .position(|word| *word == "commit")
                    .expect("a parent")
                    + 1];
                let what = if words[0] == "line" { words[1] } else { "view" };
                format!("{path} {what} {parent}")
            })
            .collect();
        assert_eq!(
            listed,
            [
                "project/records/alice.jsonl 1 1111111",
                "project/records/alice.jsonl 1 2222222",
                "project/records/alice.jsonl 2 1111111",
                "project/records/bob.jsonl 1 1111111",
                "project/records/views/ab.json view 2222222",
            ]
        );
    }

    #[test]
    fn what_is_not_a_record_file_or_a_stored_view_is_not_checked() {
        let storage = project(
            vec![parent(
                "1111111",
                &[
                    ("project/records/README.md", "notes\n"),
                    ("project/records/drafts/alice.jsonl", "one\n"),
                    ("project/approvals/alice.jsonl", "one\n"),
                ],
            )],
            &[],
            &[],
        );

        assert_eq!(checked(&storage), [] as [&str; 0]);
    }

    #[test]
    fn a_history_without_a_parent_has_nothing_to_compare() {
        let storage = project(Vec::new(), &[(ALICE, "one\n")], &[]);

        assert_eq!(checked(&storage), [] as [&str; 0]);
    }

    #[test]
    fn a_history_that_cannot_be_read_is_an_error_with_its_reason() {
        // Arrange
        let storage = InMemory::new();

        // Act / Assert: no history was given, then one that cannot be read.
        assert_eq!(
            check(Path::new("project/records"), &storage),
            Err(Unread::NotKept)
        );
        storage.set_history(Err(Unread::Parent));
        assert_eq!(
            check(Path::new("project/records"), &storage),
            Err(Unread::Parent)
        );
    }
}

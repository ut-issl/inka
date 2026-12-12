//! The records one key signed, each with the commit that added its line.
//!
//! The records a key signed are not invalidated when the key is stopped:
//! they are listed, and people decide (`spec.md`, Identity). The list is of
//! the records of the store whose `key_id` is the key's fingerprint, in the
//! order of their timestamps, each with where it stands and the commit that
//! first added its line.
//!
//! The commit is read through the storage interface
//! ([`ReadText::added_lines`]); this module only matches the lines of the
//! working tree with those of `HEAD`.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::identity::Issuers;
use crate::record::Timestamp;
use crate::record::v2::Record;
use crate::records::{RECORDS_DIR, StoreError, load_placed_with};
use crate::storage::{ReadText, Unread};

/// The commit that added the line of a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Commit {
    /// The commit, by its short id.
    Added(String),
    /// The line is in the working tree and in no commit `HEAD` holds it in:
    /// `HEAD` does not have the line.
    NotCommitted,
    /// The history cannot be read.
    Unknown,
}

/// One record a key signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub record: Record,
    /// Its file, by the path the core forms for it.
    pub path: PathBuf,
    /// Its line in the file, from 1.
    pub line: usize,
    /// The commit that added the line.
    pub commit: Commit,
}

/// The records a key signed, and why the commits are not known, when they
/// are not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedBy {
    /// In the order of their timestamps; records with the same one in the
    /// order of the store.
    pub records: Vec<Signed>,
    /// The reason the history cannot be read, when it cannot: every commit
    /// is then [`Commit::Unknown`].
    pub unread: Option<Unread>,
}

/// The records of the project of format 2 at `project_dir` whose `key_id` is
/// `key_id`, read through `reader`, each signed one verified under
/// `issuers`, and the commit that added each one's line.
///
/// The history is read only for the files that hold such a record. When it
/// cannot be read, the records are listed all the same.
///
/// # Errors
///
/// Returns what loading the records returns ([`load_placed_with`]), and
/// [`StoreError::Read`] when a file that holds such a record cannot be read
/// again.
pub fn signed_by(
    project_dir: &Path,
    reader: &dyn ReadText,
    issuers: &Issuers,
    key_id: &str,
) -> Result<SignedBy, StoreError> {
    let records_dir = project_dir.join(RECORDS_DIR);
    let placed: Vec<_> = load_placed_with(&records_dir, reader, issuers)?
        .into_iter()
        .filter(|placed| {
            placed
                .record
                .signature()
                .is_some_and(|signature| signature.key_id == key_id)
        })
        .collect();

    let files: BTreeSet<&Path> = placed.iter().map(|placed| placed.path.as_path()).collect();
    let mut unread = None;
    let mut commits: HashMap<&Path, Vec<Commit>> = HashMap::new();
    for file in files {
        let inside = file.strip_prefix(project_dir).unwrap_or(file);
        let added = match reader.added_lines(project_dir, inside) {
            Ok(added) => added,
            Err(reason) => {
                unread = Some(reason);
                break;
            }
        };
        let mut of_head: HashMap<&[u8], &str> = HashMap::new();
        for added in &added {
            of_head
                .entry(without_carriage_return(&added.line))
                .or_insert(&added.commit);
        }
        let content = reader.read(file).map_err(|source| StoreError::Read {
            path: file.to_owned(),
            source,
        })?;
        let of_file = lines(&content)
            .into_iter()
            .map(|line| match of_head.get(without_carriage_return(line)) {
                Some(commit) => Commit::Added((*commit).to_owned()),
                None => Commit::NotCommitted,
            })
            .collect();
        commits.insert(file, of_file);
    }

    let mut records: Vec<Signed> = placed
        .iter()
        .map(|placed| Signed {
            record: placed.record.clone(),
            path: placed.path.clone(),
            line: placed.line,
            commit: if unread.is_some() {
                Commit::Unknown
            } else {
                commits
                    .get(placed.path.as_path())
                    .and_then(|commits| commits.get(placed.line - 1))
                    .cloned()
                    .unwrap_or(Commit::NotCommitted)
            },
        })
        .collect();
    records.sort_by(|left, right| earlier(left.record.timestamp(), right.record.timestamp()));
    Ok(SignedBy { records, unread })
}

/// The order of two timestamps in time. Both are
/// `YYYY-MM-DDThh:mm:ss(.digits)?Z`, which the order of their bytes does
/// not follow once one has a fraction: `.` comes before `Z`.
fn earlier(left: &Timestamp, right: &Timestamp) -> Ordering {
    let parts = |timestamp: &Timestamp| -> (String, String) {
        let text = timestamp.as_str().trim_end_matches('Z');
        let (seconds, fraction) = text.split_once('.').unwrap_or((text, ""));
        (
            seconds.to_owned(),
            fraction.trim_end_matches('0').to_owned(),
        )
    };
    parts(left).cmp(&parts(right))
}

/// The lines of a record file: a final line feed ends the last line and
/// does not start an empty one.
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

/// A line as it is compared: a carriage return at its end is the line
/// ending git's conversion writes in the working tree, and not part of the
/// record.
fn without_carriage_return(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::graph::Side;
    use crate::identity::test_issuer;
    use crate::record::v2::{Frontend, Label, RecordFields};
    use crate::storage::{AddedLine, InMemory};

    const PROJECT: &str = "proj";

    fn fields(approver: &str, target: &str, label: Label, timestamp: &str) -> RecordFields {
        RecordFields {
            target: target.parse().expect("a target"),
            view_hash: "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29"
                .parse()
                .expect("a hash"),
            side: Side::Pro,
            label,
            comment: (label == Label::Hold).then(|| "why".to_owned()),
            re: None,
            ancestors: Vec::new(),
            tags: Vec::new(),
            approver: approver.to_owned(),
            timestamp: timestamp.parse().expect("a timestamp"),
            phase: "M0".to_owned(),
            until: None,
            policy_hash: None,
            frontend: Frontend::ReviewArgs,
            signature: None,
        }
    }

    /// A record of `approver` signed with the device key `device`.
    fn signed(approver: &str, target: &str, label: Label, timestamp: &str, device: u8) -> Record {
        test_issuer::signed(fields(approver, target, label, timestamp), "1001", device)
    }

    fn line_of(record: &Record) -> String {
        serde_json::to_string(record).expect("JSON")
    }

    fn file(approver: &str) -> PathBuf {
        Path::new(PROJECT).join(format!("records/{approver}.jsonl"))
    }

    fn key_of(record: &Record) -> String {
        record.signature().expect("signed").key_id.clone()
    }

    /// A store with the lines given for each approver.
    fn store(files: &[(&str, &[&Record])]) -> InMemory {
        let storage = InMemory::new();
        for (approver, records) in files {
            let content: String = records
                .iter()
                .flat_map(|record| [line_of(record), "\n".to_owned()])
                .collect();
            storage.put(file(approver), content);
        }
        storage
    }

    fn added(lines: &[(&Record, &str)]) -> Vec<AddedLine> {
        lines
            .iter()
            .map(|(record, commit)| AddedLine {
                line: line_of(record).into_bytes(),
                commit: (*commit).to_owned(),
            })
            .collect()
    }

    fn listed(storage: &InMemory, key_id: &str) -> SignedBy {
        signed_by(Path::new(PROJECT), storage, &test_issuer::issuers(), key_id)
            .expect("the records load")
    }

    fn summary(listed: &SignedBy) -> Vec<(String, String, usize, Commit)> {
        listed
            .records
            .iter()
            .map(|signed| {
                (
                    signed.record.target().to_string(),
                    signed.record.timestamp().to_string(),
                    signed.line,
                    signed.commit.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn only_the_records_of_the_key_are_listed_in_the_order_of_their_timestamps() {
        // Arrange: two keys in one file, and the first key in another file
        // too, written out of time order.
        let late = signed(
            "iwata",
            "fiat:late",
            Label::Accept,
            "2026-12-08T10:00:00Z",
            1,
        );
        let other = signed(
            "iwata",
            "fiat:other",
            Label::Accept,
            "2026-12-07T00:00:00Z",
            2,
        );
        let early = signed(
            "iwata",
            "fiat:early",
            Label::Hold,
            "2026-12-07T08:30:00Z",
            1,
        );
        let fraction = signed(
            "noda",
            "fiat:fraction",
            Label::Accept,
            "2026-12-07T08:30:00.5Z",
            1,
        );
        let unsigned = Record::new(fields(
            "noda",
            "fiat:plain",
            Label::Accept,
            "2026-12-01T00:00:00Z",
        ))
        .expect("a record");
        let storage = store(&[
            ("iwata", &[&late, &other, &early]),
            ("noda", &[&fraction, &unsigned]),
        ]);
        storage.set_added_lines(Ok(BTreeMap::from([
            (
                file("iwata"),
                added(&[(&late, "1a2b3c4"), (&other, "1a2b3c4"), (&early, "5d6e7f8")]),
            ),
            (
                file("noda"),
                added(&[(&fraction, "5d6e7f8"), (&unsigned, "5d6e7f8")]),
            ),
        ])));

        // Act
        let listed = listed(&storage, &key_of(&late));

        // Assert
        assert_eq!(listed.unread, None);
        assert_eq!(
            summary(&listed),
            vec![
                (
                    "fiat:early".to_owned(),
                    "2026-12-07T08:30:00Z".to_owned(),
                    3,
                    Commit::Added("5d6e7f8".to_owned())
                ),
                (
                    "fiat:fraction".to_owned(),
                    "2026-12-07T08:30:00.5Z".to_owned(),
                    1,
                    Commit::Added("5d6e7f8".to_owned())
                ),
                (
                    "fiat:late".to_owned(),
                    "2026-12-08T10:00:00Z".to_owned(),
                    1,
                    Commit::Added("1a2b3c4".to_owned())
                ),
            ]
        );
        assert_eq!(listed.records[0].path, file("iwata"));
        assert_eq!(listed.records[0].record.label(), Label::Hold);
    }

    #[test]
    fn a_line_head_does_not_have_is_not_committed() {
        // Arrange: HEAD has the first line; the second is in the working
        // tree alone, and the first is there with CRLF.
        let first = signed(
            "iwata",
            "fiat:first",
            Label::Accept,
            "2026-12-07T08:30:00Z",
            1,
        );
        let second = signed(
            "iwata",
            "fiat:second",
            Label::Accept,
            "2026-12-08T08:30:00Z",
            1,
        );
        let storage = InMemory::new();
        storage.put(
            file("iwata"),
            format!("{}\r\n{}\r\n", line_of(&first), line_of(&second)),
        );
        storage.set_added_lines(Ok(BTreeMap::from([(
            file("iwata"),
            added(&[(&first, "1a2b3c4")]),
        )])));

        // Act
        let listed = listed(&storage, &key_of(&first));

        // Assert
        assert_eq!(
            listed
                .records
                .iter()
                .map(|signed| signed.commit.clone())
                .collect::<Vec<_>>(),
            vec![Commit::Added("1a2b3c4".to_owned()), Commit::NotCommitted]
        );
    }

    #[test]
    fn when_the_history_cannot_be_read_every_commit_is_unknown_and_the_reason_is_given() {
        // Arrange
        let record = signed(
            "iwata",
            "fiat:first",
            Label::Accept,
            "2026-12-07T08:30:00Z",
            1,
        );
        let storage = store(&[("iwata", &[&record])]);
        storage.set_added_lines(Err(Unread::Earlier));

        // Act
        let listed = listed(&storage, &key_of(&record));

        // Assert
        assert_eq!(listed.unread, Some(Unread::Earlier));
        assert_eq!(listed.records.len(), 1);
        assert_eq!(listed.records[0].commit, Commit::Unknown);
    }

    #[test]
    fn a_key_that_signed_nothing_lists_nothing_and_reads_no_history() {
        // Arrange: a history that cannot be read, which is not asked for.
        let record = signed(
            "iwata",
            "fiat:first",
            Label::Accept,
            "2026-12-07T08:30:00Z",
            1,
        );
        let storage = store(&[("iwata", &[&record])]);
        storage.set_added_lines(Err(Unread::NoGit));
        let nobody = signed(
            "iwata",
            "fiat:first",
            Label::Accept,
            "2026-12-07T08:30:00Z",
            2,
        );

        // Act
        let listed = listed(&storage, &key_of(&nobody));

        // Assert
        assert_eq!(
            listed,
            SignedBy {
                records: Vec::new(),
                unread: None
            }
        );
    }
}

//! The records one key signed, each with the commit that added its line.
//!
//! The records a key signed are not invalidated when the key is stopped:
//! they are listed, and people decide (`spec.md`, Identity). The list is of
//! the records of the store whose `key_id` is the key's fingerprint, in the
//! order of their timestamps, each with where it stands and the commit that
//! first added its line.
//!
//! The commit is read through the storage interface
//! ([`ReadText::added_lines`]); this module only matches the lines the
//! records were read from with those of `HEAD`.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::identity::Issuers;
use crate::manifest::Format;
use crate::record::Timestamp;
use crate::record::v3::Recorded;
use crate::records::{StoreError, load_lines_with, placed_in, store_dir, store_name};
use crate::storage::{AddedLine, ReadText, Unread};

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
    /// The record: on a node, or, in a project of format 3, on a part of
    /// the policy.
    pub record: Recorded,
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

/// The records of the project of `format` at `project_dir` whose `key_id` is
/// `key_id`, read through `reader`, each signed one verified under
/// `issuers`, and the commit that added each one's line.
///
/// The history is read only for the files that hold such a record. When it
/// cannot be read, the records are listed all the same.
///
/// # Errors
///
/// Returns what loading the records returns ([`load_lines_with`]): a
/// store that does not load is an error, whichever key signed the line that
/// is wrong.
pub fn signed_by(
    project_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
    key_id: &str,
) -> Result<SignedBy, StoreError> {
    with_commits(project_dir, format, reader, issuers, &|record| {
        record
            .signature()
            .is_some_and(|signature| signature.key_id == key_id)
    })
}

/// The signed records of the project of `format` at `project_dir`, read
/// through `reader` and verified under `issuers`, that the record store did
/// not hold at the commit `since`: each record the store in the working
/// tree loads whose line was not among the records the store at `since`
/// loaded, wherever it came from — a commit of the range, a file moved or
/// renamed into the store, or the working tree alone.
///
/// Both sides are the records the loader keeps ([`load_lines_with`],
/// [`placed_in`]): the files directly under the store named `*.jsonl`, and
/// of the lines of one identifier the first. A line the store held at
/// `since` only where the loader did not read it — in another kind of file,
/// or after an earlier line of the same identifier — was in no evaluation
/// then, and is added when it is read now. A record the store loaded at
/// `since` in one file and loads now in another is not added. A carriage
/// return at the end of a line is not part of it.
///
/// The records are in the order of their files and of their lines, each
/// with [`Commit::Unknown`]: the commit that added a line is not read. When
/// the store at `since` cannot be read, no record is listed, and `unread`
/// says why. When the store has no signed record, the history is not read.
///
/// # Errors
///
/// Returns what loading the records returns ([`load_lines_with`]).
pub fn added_since(
    project_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
    since: &str,
) -> Result<SignedBy, StoreError> {
    let records_dir = store_dir(project_dir, format);
    let mut placed: Vec<_> = load_lines_with(&records_dir, format, reader, issuers)?
        .into_iter()
        .filter(|placed| placed.record.signature().is_some())
        .collect();
    if placed.is_empty() {
        return Ok(SignedBy {
            records: Vec::new(),
            unread: None,
        });
    }
    let before = match reader.files_at(project_dir, Path::new(store_name(format)), since) {
        Ok(before) => before,
        Err(reason) => {
            return Ok(SignedBy {
                records: Vec::new(),
                unread: Some(reason),
            });
        }
    };
    let loaded_then = placed_in(&records_dir, format, &before, issuers);
    let held: HashSet<&[u8]> = loaded_then
        .iter()
        .map(|placed| without_carriage_return(&placed.source))
        .collect();
    placed.sort_by(|left, right| (&left.path, left.line).cmp(&(&right.path, right.line)));
    let records = placed
        .into_iter()
        .filter(|placed| !held.contains(without_carriage_return(&placed.source)))
        .map(|placed| Signed {
            record: placed.record,
            path: placed.path,
            line: placed.line,
            commit: Commit::Unknown,
        })
        .collect();
    Ok(SignedBy {
        records,
        unread: None,
    })
}

/// The records of the project at `project_dir` that `keep` keeps, each with
/// the commit that added its line, in the order of their timestamps.
fn with_commits(
    project_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
    keep: &dyn Fn(&Recorded) -> bool,
) -> Result<SignedBy, StoreError> {
    let records_dir = store_dir(project_dir, format);
    let placed: Vec<_> = load_lines_with(&records_dir, format, reader, issuers)?
        .into_iter()
        .filter(|placed| keep(&placed.record))
        .collect();

    // What HEAD holds of each file that holds such a record: each line with
    // the commit that added it.
    let files: BTreeSet<&Path> = placed.iter().map(|placed| placed.path.as_path()).collect();
    let mut unread = None;
    let mut of_head: HashMap<&Path, Vec<AddedLine>> = HashMap::new();
    for file in files {
        let inside = file.strip_prefix(project_dir).unwrap_or(file);
        match reader.added_lines(project_dir, inside) {
            Ok(added) => {
                of_head.insert(file, added);
            }
            Err(reason) => {
                unread = Some(reason);
                break;
            }
        }
    }
    let by_line: HashMap<&Path, HashMap<&[u8], &str>> = of_head
        .iter()
        .map(|(file, added)| {
            let mut by_line = HashMap::new();
            for added in added {
                by_line
                    .entry(without_carriage_return(&added.line))
                    .or_insert(added.commit.as_str());
            }
            (*file, by_line)
        })
        .collect();

    // Each record is matched by the line it was read and verified from, and
    // the file is not read again: what it holds by then may be another.
    let mut records: Vec<Signed> = placed
        .iter()
        .map(|placed| Signed {
            record: placed.record.clone(),
            path: placed.path.clone(),
            line: placed.line,
            commit: if unread.is_some() {
                Commit::Unknown
            } else {
                by_line
                    .get(placed.path.as_path())
                    .and_then(|by_line| by_line.get(without_carriage_return(&placed.source)))
                    .map_or(Commit::NotCommitted, |commit| {
                        Commit::Added((*commit).to_owned())
                    })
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
    use crate::record::v2::{Frontend, Label, Record, RecordFields};
    use crate::record::v3::{NodeFields, Part, PartFields, PartRecord};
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
        signed_by(
            Path::new(PROJECT),
            Format::V2,
            storage,
            &test_issuer::issuers(),
            key_id,
        )
        .expect("the records load")
    }

    fn summary(listed: &SignedBy) -> Vec<(String, String, usize, Commit)> {
        listed
            .records
            .iter()
            .map(|signed| {
                (
                    signed.record.target(),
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

    /// The fields of a record v3 on the node `target` by `reviewer`.
    fn on_a_node(reviewer: &str, target: &str, timestamp: &str) -> NodeFields {
        let v2 = fields(reviewer, target, Label::Accept, timestamp);
        NodeFields {
            target: v2.target,
            view_hash: v2.view_hash,
            side: v2.side,
            label: v2.label,
            comment: None,
            re: None,
            ancestors: Vec::new(),
            tags: Vec::new(),
            reviewer: v2.approver,
            timestamp: v2.timestamp,
            phase: None,
            until: None,
            policy_hash: None,
            frontend: v2.frontend,
            signature: None,
        }
    }

    /// The fields of an accept of the part `part` by `reviewer`.
    fn on_a_part(reviewer: &str, part: Part, timestamp: &str) -> PartFields {
        let node = on_a_node(reviewer, "fiat:any", timestamp);
        PartFields {
            part,
            view_hash: node.view_hash,
            label: Label::Accept,
            comment: None,
            re: None,
            reviewer: node.reviewer,
            timestamp: node.timestamp,
            phase: None,
            until: None,
            policy_hash: None,
            frontend: node.frontend,
            signature: None,
        }
    }

    fn line_v3(record: &Recorded) -> String {
        serde_json::to_string(record).expect("JSON")
    }

    /// A store of format 3 with the lines given for each reviewer.
    fn store_v3(files: &[(&str, &[&Recorded])]) -> InMemory {
        let storage = InMemory::new();
        for (reviewer, records) in files {
            let content: String = records
                .iter()
                .flat_map(|record| [line_v3(record), "\n".to_owned()])
                .collect();
            storage.put(file(reviewer), content);
        }
        storage
    }

    fn added_v3(lines: &[(&Recorded, &str)]) -> Vec<AddedLine> {
        lines
            .iter()
            .map(|(record, commit)| AddedLine {
                line: line_v3(record).into_bytes(),
                commit: (*commit).to_owned(),
            })
            .collect()
    }

    #[test]
    fn in_a_project_of_format_3_the_records_of_the_key_on_nodes_and_on_parts_are_listed() {
        // Arrange: a key with a record on a node and records on parts, in
        // two files and out of time order; beside them a record on a part
        // of another key and an unsigned one. HEAD has every line but the
        // last of the key's.
        let key = 1;
        let node = Recorded::Node(test_issuer::signed(
            on_a_node("iwata", "fiat:leaf", "2026-12-08T10:00:00Z"),
            "1001",
            key,
        ));
        let role = Recorded::Part(test_issuer::signed(
            on_a_part(
                "iwata",
                Part::Role("chief".to_owned()),
                "2026-12-07T08:30:00Z",
            ),
            "1001",
            key,
        ));
        let other = Recorded::Part(test_issuer::signed(
            on_a_part("iwata", Part::Phases, "2026-12-07T00:00:00Z"),
            "1001",
            2,
        ));
        let list = Recorded::Part(test_issuer::signed(
            on_a_part("noda", Part::List, "2026-12-09T09:00:00Z"),
            "1001",
            key,
        ));
        let unsigned = Recorded::Part(
            PartRecord::new(on_a_part("noda", Part::Current, "2026-12-01T00:00:00Z"))
                .expect("a record"),
        );
        let storage = store_v3(&[
            ("iwata", &[&node, &other, &role]),
            ("noda", &[&unsigned, &list]),
        ]);
        storage.set_added_lines(Ok(BTreeMap::from([
            (
                file("iwata"),
                added_v3(&[(&node, "1a2b3c4"), (&other, "1a2b3c4"), (&role, "5d6e7f8")]),
            ),
            (file("noda"), added_v3(&[(&unsigned, "5d6e7f8")])),
        ])));
        let key_id = node.signature().expect("signed").key_id.clone();

        // Act
        let listed = signed_by(
            Path::new(PROJECT),
            Format::V3,
            &storage,
            &test_issuer::issuers(),
            &key_id,
        )
        .expect("the records load");

        // Assert: the three of the key, by their timestamps, each where it
        // stands and with the commit of its line.
        assert_eq!(listed.unread, None);
        let found: Vec<_> = listed
            .records
            .iter()
            .map(|signed| {
                (
                    signed.record.target(),
                    signed.path.clone(),
                    signed.line,
                    signed.commit.clone(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    "policy:role:chief".to_owned(),
                    file("iwata"),
                    3,
                    Commit::Added("5d6e7f8".to_owned())
                ),
                (
                    "fiat:leaf".to_owned(),
                    file("iwata"),
                    1,
                    Commit::Added("1a2b3c4".to_owned())
                ),
                (
                    "policy:list".to_owned(),
                    file("noda"),
                    2,
                    Commit::NotCommitted
                ),
            ]
        );
        // Each is the record of its line, on a part or on a node, verified.
        for (signed, record) in listed.records.iter().zip([&role, &node, &list]) {
            assert_eq!(line_v3(&signed.record), line_v3(record));
            assert_eq!(
                matches!(signed.record, Recorded::Part(_)),
                matches!(record, Recorded::Part(_))
            );
        }
        assert!(listed.records.iter().all(|signed| match &signed.record {
            Recorded::Node(record) => record.signer().is_some(),
            Recorded::Part(record) => record.signer().is_some(),
        }));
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
    fn added_since_lists_the_signed_lines_of_the_range_and_of_the_working_tree() {
        // Arrange: in one file, a line from before the range, one a commit
        // of the range added, an unsigned one of the range, and one in the
        // working tree alone; another key's line of the range in another
        // file, listed first by its file.
        let before = signed(
            "iwata",
            "fiat:before",
            Label::Accept,
            "2026-12-09T00:00:00Z",
            1,
        );
        let in_range = signed(
            "iwata",
            "fiat:range",
            Label::Accept,
            "2026-12-08T00:00:00Z",
            1,
        );
        let unsigned = Record::new(fields(
            "iwata",
            "fiat:unsigned",
            Label::Accept,
            "2026-12-08T00:00:00Z",
        ))
        .expect("a record");
        let uncommitted = signed(
            "iwata",
            "fiat:tree",
            Label::Accept,
            "2026-12-07T00:00:00Z",
            1,
        );
        let other = signed(
            "aoki",
            "fiat:other",
            Label::Accept,
            "2026-12-10T00:00:00Z",
            2,
        );
        let storage = store(&[
            ("iwata", &[&before, &in_range, &unsigned, &uncommitted]),
            ("aoki", &[&other]),
        ]);
        // At `since` the store held `before` alone, in the file of the same
        // approver named in another case: a record that moved inside the
        // store is not added.
        storage.set_files_at(Ok(BTreeMap::from([(
            "main".to_owned(),
            BTreeMap::from([(
                Path::new(PROJECT).join("records/Iwata.jsonl"),
                format!("{}\r\n", line_of(&before)).into_bytes(),
            )]),
        )])));

        // Act
        let listed = added_since(
            Path::new(PROJECT),
            Format::V2,
            &storage,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");

        // Assert
        assert_eq!(listed.unread, None);
        assert_eq!(
            summary(&listed)
                .into_iter()
                .map(|(target, _, line, commit)| (target, line, commit))
                .collect::<Vec<_>>(),
            vec![
                ("fiat:other".to_owned(), 1, Commit::Unknown),
                ("fiat:range".to_owned(), 2, Commit::Unknown),
                ("fiat:tree".to_owned(), 4, Commit::Unknown),
            ]
        );

        // When the store at `since` cannot be read, nothing is listed and
        // that is said.
        storage.set_files_at(Err(Unread::Earlier));
        let unread = added_since(
            Path::new(PROJECT),
            Format::V2,
            &storage,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");
        assert_eq!(unread.unread, Some(Unread::Earlier));
        assert_eq!(unread.records, Vec::new());
    }

    #[test]
    fn in_a_project_of_format_3_added_since_lists_the_signed_records_on_nodes_and_on_parts() {
        // Arrange: at `since` the store held a signed record on a node and a
        // signed record on a part. Since then it gained a signed record on
        // a part and an unsigned one in the same file, and a signed record
        // on a node in another file.
        let node_before = Recorded::Node(test_issuer::signed(
            on_a_node("iwata", "fiat:before", "2026-12-05T00:00:00Z"),
            "1001",
            1,
        ));
        let part_before = Recorded::Part(test_issuer::signed(
            on_a_part("iwata", Part::Phases, "2026-12-06T00:00:00Z"),
            "1001",
            1,
        ));
        let part_added = Recorded::Part(test_issuer::signed(
            on_a_part("iwata", Part::List, "2026-12-07T00:00:00Z"),
            "1001",
            1,
        ));
        let unsigned = Recorded::Part(
            PartRecord::new(on_a_part("iwata", Part::Current, "2026-12-08T00:00:00Z"))
                .expect("a record"),
        );
        let node_added = Recorded::Node(test_issuer::signed(
            on_a_node("noda", "fiat:added", "2026-12-09T00:00:00Z"),
            "1002",
            2,
        ));
        let storage = store_v3(&[
            (
                "iwata",
                &[&node_before, &part_before, &unsigned, &part_added],
            ),
            ("noda", &[&node_added]),
        ]);
        storage.set_files_at(Ok(BTreeMap::from([(
            "main".to_owned(),
            BTreeMap::from([(
                file("iwata"),
                format!("{}\n{}\n", line_v3(&node_before), line_v3(&part_before)).into_bytes(),
            )]),
        )])));

        // Act
        let listed = added_since(
            Path::new(PROJECT),
            Format::V3,
            &storage,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");

        // Assert: the two signed records added, on a part and on a node,
        // each with its file and its line.
        assert_eq!(listed.unread, None);
        assert_eq!(
            listed
                .records
                .iter()
                .map(|signed| (
                    signed.record.clone(),
                    signed.path.clone(),
                    signed.line,
                    signed.commit.clone()
                ))
                .collect::<Vec<_>>(),
            vec![
                (part_added, file("iwata"), 4, Commit::Unknown),
                (node_added, file("noda"), 1, Commit::Unknown),
            ]
        );
    }

    #[test]
    fn a_line_brought_into_the_store_from_outside_it_is_added() {
        // Arrange: at `since` the store held `kept` and nothing else;
        // `moved` was outside it, in a file renamed into it since.
        let kept = signed(
            "iwata",
            "fiat:kept",
            Label::Accept,
            "2026-12-07T00:00:00Z",
            1,
        );
        let moved = signed(
            "iwata",
            "fiat:moved",
            Label::Accept,
            "2026-12-07T00:00:00Z",
            1,
        );
        let storage = store(&[("iwata", &[&kept, &moved])]);
        storage.set_files_at(Ok(BTreeMap::from([(
            "main".to_owned(),
            BTreeMap::from([
                (
                    Path::new(PROJECT).join("records/iwata.jsonl"),
                    format!("{}\n", line_of(&kept)).into_bytes(),
                ),
                // Outside the store: what `files_at` gives for it is not
                // under `records/`, and is not counted.
                (
                    Path::new(PROJECT).join("elsewhere/iwata.jsonl"),
                    format!("{}\n", line_of(&moved)).into_bytes(),
                ),
            ]),
        )])));

        // Act
        let listed = added_since(
            Path::new(PROJECT),
            Format::V2,
            &storage,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");

        // Assert
        assert_eq!(
            summary(&listed)
                .into_iter()
                .map(|(target, _, line, _)| (target, line))
                .collect::<Vec<_>>(),
            vec![("fiat:moved".to_owned(), 2)]
        );
    }

    #[test]
    fn a_line_the_store_held_where_it_was_not_read_is_added() {
        // Arrange: at `since`, `notes.txt` held `copied`, and `iwata.jsonl`
        // held `kept`: the loader reads only `*.jsonl`, so `copied` was in no
        // evaluation. It is in `iwata.jsonl` now.
        let kept = signed(
            "iwata",
            "fiat:kept",
            Label::Accept,
            "2026-12-07T00:00:00Z",
            1,
        );
        let copied = signed(
            "iwata",
            "fiat:copied",
            Label::Accept,
            "2026-12-07T00:00:00Z",
            1,
        );
        let storage = store(&[("iwata", &[&kept, &copied])]);
        storage.set_files_at(Ok(BTreeMap::from([(
            "main".to_owned(),
            BTreeMap::from([
                (
                    Path::new(PROJECT).join("records/iwata.jsonl"),
                    format!("{}\n", line_of(&kept)).into_bytes(),
                ),
                (
                    Path::new(PROJECT).join("records/notes.txt"),
                    format!("{}\n", line_of(&copied)).into_bytes(),
                ),
            ]),
        )])));

        // Act
        let listed = added_since(
            Path::new(PROJECT),
            Format::V2,
            &storage,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");

        // Assert
        assert_eq!(
            summary(&listed)
                .into_iter()
                .map(|(target, _, line, _)| (target, line))
                .collect::<Vec<_>>(),
            vec![("fiat:copied".to_owned(), 2)]
        );
    }

    #[test]
    fn a_line_the_loader_left_out_then_and_reads_now_is_added() {
        // Arrange: two lines of one identifier, the same judgement under two
        // certificates. At `since` the store held both in `iwata.jsonl`, and
        // the loader kept `first` and left `planted` out. Now `planted` is
        // also in `IWATA.jsonl`, the same approver's file, which sorts
        // first: the loader keeps `planted`, a line no evaluation read
        // before.
        let fields = || fields("iwata", "fiat:held", Label::Accept, "2026-12-07T00:00:00Z");
        let first = test_issuer::signed_as(fields(), "1001", 1, "iwata");
        let planted = test_issuer::signed_as(fields(), "1001", 1, "Planted");
        assert_eq!(first.id(), planted.id());
        assert_ne!(line_of(&first), line_of(&planted));
        let storage = store(&[("IWATA", &[&planted]), ("iwata", &[&first, &planted])]);
        storage.set_files_at(Ok(BTreeMap::from([(
            "main".to_owned(),
            BTreeMap::from([(
                Path::new(PROJECT).join("records/iwata.jsonl"),
                format!("{}\n{}\n", line_of(&first), line_of(&planted)).into_bytes(),
            )]),
        )])));

        // Act
        let listed = added_since(
            Path::new(PROJECT),
            Format::V2,
            &storage,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");

        // Assert: `planted` is checked, from the file it is read from now.
        assert_eq!(listed.records.len(), 1);
        assert_eq!(listed.records[0].path, file("IWATA"));
        assert_eq!(listed.records[0].line, 1);
        assert_eq!(listed.records[0].record, Recorded::Node(planted.clone()));

        // Had the loader kept `first` now as then, nothing would be added.
        let unchanged = store(&[("iwata", &[&first, &planted])]);
        unchanged.set_files_at(Ok(BTreeMap::from([(
            "main".to_owned(),
            BTreeMap::from([(
                Path::new(PROJECT).join("records/iwata.jsonl"),
                format!("{}\n{}\n", line_of(&first), line_of(&planted)).into_bytes(),
            )]),
        )])));
        let none = added_since(
            Path::new(PROJECT),
            Format::V2,
            &unchanged,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");
        assert_eq!(none.records, Vec::new());
    }

    #[test]
    fn with_no_signed_record_the_history_is_not_read() {
        let storage = InMemory::new();
        storage.set_files_at(Err(Unread::NoGit));

        let listed = added_since(
            Path::new(PROJECT),
            Format::V2,
            &storage,
            &test_issuer::issuers(),
            "main",
        )
        .expect("the records load");

        assert_eq!(listed.unread, None);
        assert_eq!(listed.records, Vec::new());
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

    /// A storage whose file at `changed` holds `then` once it has been read:
    /// another writer, between two reads.
    struct ChangesAfterRead<'a> {
        storage: &'a InMemory,
        changed: PathBuf,
        then: Vec<u8>,
        reads: std::sync::Mutex<usize>,
    }

    impl ReadText for ChangesAfterRead<'_> {
        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            let read = self.storage.read(path);
            if path == self.changed {
                *self.reads.lock().expect("not poisoned") += 1;
                self.storage.put(path, self.then.clone());
            }
            read
        }

        fn list(&self, dir: &Path) -> std::io::Result<Vec<crate::storage::Entry>> {
            self.storage.list(dir)
        }

        fn added_lines(&self, project: &Path, file: &Path) -> Result<Vec<AddedLine>, Unread> {
            self.storage.added_lines(project, file)
        }
    }

    #[test]
    fn a_record_is_matched_by_the_line_it_was_read_from_and_the_file_is_read_once() {
        // Arrange: HEAD has the line of the record. Once the file is read,
        // another writer puts a line HEAD does not have in its place.
        let record = signed(
            "iwata",
            "fiat:first",
            Label::Accept,
            "2026-12-07T08:30:00Z",
            1,
        );
        let other = signed(
            "iwata",
            "fiat:other",
            Label::Accept,
            "2026-12-08T08:30:00Z",
            1,
        );
        let storage = store(&[("iwata", &[&record])]);
        storage.set_added_lines(Ok(BTreeMap::from([(
            file("iwata"),
            added(&[(&record, "1a2b3c4")]),
        )])));
        let changing = ChangesAfterRead {
            storage: &storage,
            changed: file("iwata"),
            then: format!("{}\n", line_of(&other)).into_bytes(),
            reads: std::sync::Mutex::new(0),
        };

        // Act
        let listed = signed_by(
            Path::new(PROJECT),
            Format::V2,
            &changing,
            &test_issuer::issuers(),
            &key_of(&record),
        )
        .expect("the records load");

        // Assert: the record read, with the commit of the line it was read
        // from; the file was read once.
        assert_eq!(
            summary(&listed),
            vec![(
                "fiat:first".to_owned(),
                "2026-12-07T08:30:00Z".to_owned(),
                1,
                Commit::Added("1a2b3c4".to_owned())
            )]
        );
        assert_eq!(*changing.reads.lock().expect("not poisoned"), 1);
    }
}

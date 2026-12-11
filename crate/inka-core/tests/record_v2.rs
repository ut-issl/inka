//! The record v2, its store under `records/`, the local views stored beside
//! the records, and the frozen v2 record vectors.
//!
//! `record.rs` does this for v1 and `approvals/`. The golden half replays
//! `tests/golden/record/v2/`: each vector freezes one stored line, the
//! canonical bytes it reduces to and its identifier, all three computed from
//! the text of the specification by a program other than inka. The directory
//! is append-only, guarded in CI, and a failure is never fixed by updating a
//! file.

use std::fs;
use std::path::{Path, PathBuf};

use inka_core::approvals::{self, StoreError};
use inka_core::graph::Side;
use inka_core::hash::{
    InterfaceHash, LocalView, StoredEntry, StoredEvidence, StoredView, StoredViewError, ViewHash,
};
use inka_core::manifest::Format;
use inka_core::record::Target;
use inka_core::record::v2::{
    Frontend, Label, Record, RecordError, RecordFields, RecordId, Signature,
};
use inka_core::records::{self, RECORDS_DIR, VIEWS_DIR};
use inka_core::storage::{InMemory, LOCK_FILE, Pinned, WorkingTree};
use inka_core::view::{Deadline, EvidenceKind, Mode};
use serde::Deserialize;

mod common;
use common::golden_dir;

/// The working tree a store under `records_dir` is written through. These
/// tests have a records directory and no project around it, so the tree is
/// rooted at the directory itself, or at the nearest one above it that is
/// there: the root is where the lock of a write is kept.
fn tree(records_dir: &Path) -> WorkingTree {
    let root = records_dir
        .ancestors()
        .find(|directory| directory.is_dir())
        .expect("a temporary directory is there");
    WorkingTree::new(root)
}

/// Appends one v2 record to the store on disk, as one operation.
fn append(records_dir: &Path, record: &Record) -> Result<(), StoreError> {
    records::append(&tree(records_dir), records_dir, record)
}

/// Stores one local view in the store on disk, as one operation.
fn store_view(records_dir: &Path, hash: ViewHash, view: &StoredView) -> Result<(), StoreError> {
    records::store_view(&tree(records_dir), records_dir, hash, view)
}

/// Appends one v1 record to a store of format 1 on disk.
fn append_v1(approvals_dir: &Path, record: &inka_core::record::Record) -> Result<(), StoreError> {
    approvals::append(&tree(approvals_dir), approvals_dir, record)
}

/// The names of the entries of `directory` as a reader of the project sees
/// them: without the lock of the working tree, which is no file of the
/// project.
fn entries(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name != LOCK_FILE)
        .collect();
    names.sort();
    names
}

const VIEW_HASH: &str = "sha256:59481b66866b8ca5f21be852caa2f692a757841d5f58221fa189b2e12a6b42a5";
const HOLD_ID: &str = "sha256:831829c5b15d30a4f96006b141ef4c4d3aea614388917a18cd06d84d255008aa";
const OTHER_HASH: &str = "sha256:0fef13daf03cb7da628fb098ceafed6d994477def2c07c65bf50b2fcaf946005";

fn hold_id() -> RecordId {
    HOLD_ID.parse().expect("a valid identifier")
}

/// The fields of an unsigned accept on a pro-side fiat, by `approver`.
fn fields(approver: &str) -> RecordFields {
    RecordFields {
        target: Target::new(Mode::Fiat, "mass_margin").expect("a valid target"),
        view_hash: VIEW_HASH.parse().expect("a valid digest"),
        side: Side::Pro,
        label: Label::Accept,
        comment: None,
        re: None,
        ancestors: vec![["root".to_owned(), "mass_margin".to_owned()]],
        tags: vec!["mass".to_owned()],
        approver: approver.to_owned(),
        timestamp: "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
        phase: "M3".to_owned(),
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    }
}

/// Valid fields for a record of `label`.
fn fields_of(label: Label) -> RecordFields {
    let base = fields("iwata");
    match label {
        Label::Accept => base,
        Label::Resolved => RecordFields {
            label,
            side: Side::Con,
            ..base
        },
        Label::Hold => RecordFields {
            label,
            comment: Some("the margin math is wrong".to_owned()),
            ..base
        },
        Label::Abstain => RecordFields { label, ..base },
        Label::Release => RecordFields {
            label,
            comment: Some("the math was redone".to_owned()),
            re: Some(hold_id()),
            ..base
        },
        Label::Dismiss => RecordFields {
            label,
            side: Side::Con,
            comment: Some("the evidence cannot be gathered".to_owned()),
            ..base
        },
    }
}

fn signature() -> Signature {
    Signature {
        key_id: "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8".to_owned(),
        sig: "a-signature".to_owned(),
        cert: "a-certificate".to_owned(),
    }
}

const LABELS: [Label; 5] = [
    Label::Accept,
    Label::Resolved,
    Label::Hold,
    Label::Abstain,
    Label::Release,
];

fn record(fields: RecordFields) -> Record {
    Record::new(fields).expect("a valid record")
}

fn error(fields: RecordFields) -> RecordError {
    Record::new(fields).expect_err("the fields break an invariant")
}

#[test]
fn a_record_of_each_label_is_written_and_read_back_unchanged_signed_and_unsigned() {
    for label in LABELS {
        for signature in [None, Some(signature())] {
            // Arrange
            let dir = tempfile::tempdir().expect("a temporary directory");
            let original = record(RecordFields {
                signature: signature.clone(),
                ..fields_of(label)
            });

            // Act
            append(dir.path(), &original).expect("the record appends");
            let loaded = records::load_dir(dir.path()).expect("the store loads");

            // Assert
            assert_eq!(loaded, vec![original.clone()], "{label:?}");
            assert_eq!(loaded[0].label(), label);
            assert_eq!(loaded[0].signature(), signature);
            let text = fs::read_to_string(dir.path().join("iwata.jsonl")).expect("the file");
            assert_eq!(text.lines().count(), 1);
            assert_eq!(
                Record::from_line(text.trim_end()).expect("the line parses"),
                original
            );
        }
    }
}

#[test]
fn every_key_is_written_with_the_absent_ones_as_null() {
    // Act
    let line = serde_json::to_string(&record(fields("iwata"))).expect("serializes");

    // Assert: the storage order, the one the specification lists.
    assert_eq!(
        line,
        format!(
            "{{\"v\":2,\"target\":\"fiat:mass_margin\",\"view_hash\":\"{VIEW_HASH}\",\
             \"side\":\"pro\",\"label\":\"accept\",\"comment\":null,\"re\":null,\
             \"ancestors\":[[\"root\",\"mass_margin\"]],\"tags\":[\"mass\"],\
             \"approver\":\"iwata\",\"timestamp\":\"2026-12-07T08:30:00Z\",\"phase\":\"M3\",\
             \"until\":null,\"policy_hash\":null,\"frontend\":\"review\",\"key_id\":null,\
             \"sig\":null,\"cert\":null}}"
        )
    );
}

#[test]
fn the_four_front_ends_are_spelled_as_decided() {
    let spelled: Vec<String> = [
        Frontend::Browser,
        Frontend::Serve,
        Frontend::Review,
        Frontend::ReviewArgs,
    ]
    .into_iter()
    .map(|frontend| {
        let record = record(RecordFields {
            frontend,
            ..fields("iwata")
        });
        let json = serde_json::to_value(&record).expect("serializes");
        assert_eq!(json["frontend"], frontend.name());
        frontend.name().to_owned()
    })
    .collect();

    assert_eq!(spelled, ["browser", "serve", "review", "review-args"]);
}

#[test]
fn a_release_needs_re_and_only_a_release_or_an_abstain_takes_one() {
    // A release without `re` ends nothing.
    assert_eq!(
        error(RecordFields {
            re: None,
            ..fields_of(Label::Release)
        }),
        RecordError::ReleaseWithoutRe
    );
    // An abstain may refer to a hold, or to none.
    record(RecordFields {
        re: Some(hold_id()),
        ..fields_of(Label::Abstain)
    });
    record(fields_of(Label::Abstain));
    // A judgement on a node refers to no hold.
    for label in [Label::Accept, Label::Resolved, Label::Hold, Label::Dismiss] {
        assert_eq!(
            error(RecordFields {
                re: Some(hold_id()),
                ..fields_of(label)
            }),
            RecordError::UnexpectedRe { label }
        );
    }
}

#[test]
fn a_hold_a_release_and_a_dismissal_must_say_why() {
    for label in [Label::Hold, Label::Release, Label::Dismiss] {
        assert_eq!(
            error(RecordFields {
                comment: None,
                ..fields_of(label)
            }),
            RecordError::MissingComment { label }
        );
        assert_eq!(
            error(RecordFields {
                comment: Some("  ".to_owned()),
                ..fields_of(label)
            }),
            RecordError::Blank { field: "comment" }
        );
    }
}

#[test]
fn an_accept_is_on_the_pro_side_and_a_resolved_on_the_con_side() {
    assert_eq!(
        error(RecordFields {
            side: Side::Con,
            ..fields_of(Label::Accept)
        }),
        RecordError::LabelOnWrongSide {
            label: Label::Accept,
            side: Side::Con
        }
    );
    assert_eq!(
        error(RecordFields {
            side: Side::Pro,
            ..fields_of(Label::Resolved)
        }),
        RecordError::LabelOnWrongSide {
            label: Label::Resolved,
            side: Side::Pro
        }
    );
    // A dismissal sets aside a counterclaim: it is on the con side only.
    assert_eq!(
        error(RecordFields {
            side: Side::Pro,
            ..fields_of(Label::Dismiss)
        }),
        RecordError::LabelOnWrongSide {
            label: Label::Dismiss,
            side: Side::Pro
        }
    );
    record(fields_of(Label::Dismiss));
    // A hold, an abstain and a release are on either side.
    for label in [Label::Hold, Label::Abstain, Label::Release] {
        for side in [Side::Pro, Side::Con] {
            record(RecordFields {
                side,
                ..fields_of(label)
            });
        }
    }
}

#[test]
fn a_dismissal_that_breaks_a_rule_of_its_label_is_refused_when_read() {
    // Arrange: a dismissal as it is written, then broken one way at a time.
    let line = serde_json::to_value(record(fields_of(Label::Dismiss))).expect("serializes");
    let broken = |field: &str, value: serde_json::Value| {
        let mut line = line.clone();
        line[field] = value;
        Record::from_line(&line.to_string())
            .expect_err("the line breaks a rule of its label")
            .to_string()
    };

    // Act & Assert
    assert!(
        Record::from_line(&line.to_string()).is_ok(),
        "the dismissal itself reads"
    );
    assert_eq!(
        broken("side", serde_json::json!("pro")),
        RecordError::LabelOnWrongSide {
            label: Label::Dismiss,
            side: Side::Pro
        }
        .to_string()
    );
    assert_eq!(
        broken("re", serde_json::json!(hold_id().to_string())),
        RecordError::UnexpectedRe {
            label: Label::Dismiss
        }
        .to_string()
    );
    assert_eq!(
        broken("comment", serde_json::Value::Null),
        RecordError::MissingComment {
            label: Label::Dismiss
        }
        .to_string()
    );
    assert_eq!(
        broken("comment", serde_json::json!("  ")),
        RecordError::Blank { field: "comment" }.to_string()
    );
}

#[test]
fn a_signature_is_all_three_fields_or_none() {
    let signed = serde_json::to_value(record(RecordFields {
        signature: Some(signature()),
        ..fields("iwata")
    }))
    .expect("serializes");

    for field in ["key_id", "sig", "cert"] {
        let mut partial = signed.clone();
        partial[field] = serde_json::Value::Null;
        let error = Record::from_line(&partial.to_string()).expect_err("a partial signature");
        assert!(
            error.to_string().contains("all present"),
            "{field}: {error}"
        );
    }
}

#[test]
fn two_records_that_differ_only_in_sig_and_cert_have_the_same_identifier() {
    // Arrange
    let unsigned = record(fields("iwata"));
    let signed = record(RecordFields {
        signature: Some(signature()),
        ..fields("iwata")
    });
    let renewed = record(RecordFields {
        signature: Some(Signature {
            sig: "another-signature".to_owned(),
            cert: "a-renewed-certificate".to_owned(),
            ..signature()
        }),
        ..fields("iwata")
    });

    // Act & Assert: `sig` and `cert` are not among the canonical bytes.
    assert_ne!(signed, renewed);
    assert_eq!(signed.id(), renewed.id());
    assert_eq!(signed.canonical_bytes(), renewed.canonical_bytes());
    // `key_id` is: it ties the record to its certificate.
    assert_ne!(unsigned.id(), signed.id());
}

/// One change to the fields of a record.
type Edit = fn(&mut RecordFields);

#[test]
fn a_change_of_any_other_field_changes_the_identifier() {
    // Arrange: the fields of a release, which uses every field, signed.
    let base = RecordFields {
        signature: Some(signature()),
        until: Some("FM".to_owned()),
        policy_hash: Some(VIEW_HASH.to_owned()),
        ..fields_of(Label::Release)
    };
    let edits: [(&str, Edit); 16] = [
        ("target", |f| {
            f.target = Target::new(Mode::Fiat, "other").expect("a valid target");
        }),
        ("kind", |f| {
            f.target = Target::new(Mode::Bind, "mass_margin").expect("a valid target");
        }),
        ("view_hash", |f| {
            f.view_hash = OTHER_HASH.parse().expect("a valid digest");
        }),
        ("side", |f| f.side = Side::Con),
        ("label", |f| f.label = Label::Abstain),
        ("comment", |f| f.comment = Some("another reason".to_owned())),
        ("re", |f| {
            f.re = Some(OTHER_HASH.parse().expect("a valid identifier"));
        }),
        ("ancestors", |f| f.ancestors = Vec::new()),
        ("tags", |f| f.tags = Vec::new()),
        ("approver", |f| f.approver = "tanaka".to_owned()),
        ("timestamp", |f| {
            f.timestamp = "2026-12-07T08:30:01Z".parse().expect("a valid timestamp");
        }),
        ("phase", |f| f.phase = "M4".to_owned()),
        ("until", |f| f.until = None),
        ("policy_hash", |f| f.policy_hash = None),
        ("frontend", |f| f.frontend = Frontend::ReviewArgs),
        ("key_id", |f| {
            f.signature = Some(Signature {
                key_id: "SHA256:another".to_owned(),
                ..signature()
            });
        }),
    ];
    let id = record(base.clone()).id();

    // Act & Assert: sixteen fields besides `v`, `sig` and `cert`.
    for (field, edit) in edits {
        let mut fields = base.clone();
        edit(&mut fields);
        assert_ne!(record(fields).id(), id, "{field}");
    }
}

#[test]
fn a_tag_is_what_the_argument_can_write_and_an_ancestor_is_a_block_id() {
    // A tag need not start as an identifier does; an ancestor must.
    let tagged = record(RecordFields {
        tags: vec!["2fa".to_owned(), "-legacy".to_owned(), "mass".to_owned()],
        ..fields("iwata")
    });
    assert_eq!(tagged.tags(), ["2fa", "-legacy", "mass"]);
    let read_back = Record::from_line(&serde_json::to_string(&tagged).expect("serializes"))
        .expect("the stored line reads");
    assert_eq!(read_back, tagged);

    for tag in ["", "two words", "#mass", "mass.margin"] {
        assert_eq!(
            error(RecordFields {
                tags: vec![tag.to_owned()],
                ..fields("iwata")
            }),
            RecordError::InvalidTag(tag.to_owned()),
            "{tag:?}"
        );
    }
    for id in ["2fa", "-legacy", "sub/root", ""] {
        assert_eq!(
            error(RecordFields {
                ancestors: vec![[id.to_owned(), "mass_margin".to_owned()]],
                ..fields("iwata")
            }),
            RecordError::InvalidAncestor(id.to_owned()),
            "{id:?}"
        );
    }
}

#[test]
fn a_blank_phase_a_control_character_and_a_path_in_an_ancestor_are_refused_when_written() {
    assert_eq!(
        error(RecordFields {
            phase: " ".to_owned(),
            ..fields("iwata")
        }),
        RecordError::Blank { field: "phase" }
    );
    assert_eq!(
        error(RecordFields {
            until: Some("M3\u{1}".to_owned()),
            ..fields("iwata")
        }),
        RecordError::ControlCharacters { field: "until" }
    );
    assert_eq!(
        error(RecordFields {
            ancestors: vec![["sub/root".to_owned(), "mass_margin".to_owned()]],
            ..fields("iwata")
        }),
        RecordError::InvalidAncestor("sub/root".to_owned())
    );
}

#[test]
fn a_blank_phase_a_control_character_and_a_path_in_an_ancestor_are_refused_when_read() {
    let good = line_of(fields("iwata"));
    let cases = [
        (
            "a blank phase",
            good.replace("\"phase\":\"M3\"", "\"phase\":\" \""),
            "phase must not be blank",
        ),
        (
            "a control character in `until`",
            good.replace("\"until\":null", "\"until\":\"M3\\u0001\""),
            "until must not contain control characters",
        ),
        (
            "an ancestor that is a path",
            good.replace(
                "[\"root\",\"mass_margin\"]",
                "[\"sub/root\",\"mass_margin\"]",
            ),
            "`sub/root` in `ancestors` is not a block id",
        ),
    ];

    for (name, line, expected) in cases {
        assert_ne!(line, good, "{name}: the line was changed");
        // Read as a stored line, and read from a file of the store.
        let read = Record::from_line(&line).expect_err("the line breaks an invariant");
        assert!(read.to_string().contains(expected), "{name}: {read}");
        let (_, at, message, _dir) = malformed(&format!("{line}\n"));
        assert_eq!(at, 1, "{name}");
        assert!(message.contains(expected), "{name}: {message}");
    }
}

#[test]
fn a_record_of_another_version_says_so_however_it_is_read() {
    // Arrange: a v1 record, which has none of the keys v2 added.
    let v1 = format!(
        "{{\"v\":1,\"target\":\"fiat:mass_margin\",\"view_hash\":\"{VIEW_HASH}\",\
         \"label\":\"approve\",\"comment\":null,\"approver\":\"iwata\",\"key_id\":\"iwata\",\
         \"timestamp\":\"2026-09-10T08:30:00Z\",\"phase\":\"M3\",\"until\":null,\
         \"policy_hash\":null,\"sig\":\"\"}}"
    );

    // Act: as a stored line, as text, and as a value.
    let from_line = Record::from_line(&v1).expect_err("v1 is not this layout");
    let from_text = serde_json::from_str::<Record>(&v1).expect_err("v1 is not this layout");
    let value: serde_json::Value = serde_json::from_str(&v1).expect("it is JSON");
    let from_value = serde_json::from_value::<Record>(value).expect_err("v1 is not this layout");

    // Assert: the version each time, not the first key the layouts disagree on.
    for message in [
        from_line.to_string(),
        from_text.to_string(),
        from_value.to_string(),
    ] {
        assert!(
            message.contains("record version 1 is not supported"),
            "{message}"
        );
    }
    // A v2 record still reads either way, and what is wrong with one is
    // still said.
    let good = line_of(fields("iwata"));
    assert_eq!(
        serde_json::from_str::<Record>(&good).expect("a v2 record deserializes"),
        Record::from_line(&good).expect("and reads as a line")
    );
    let unknown = good.replace("\"v\":2,", "\"v\":2,\"note\":1,");
    let error = serde_json::from_str::<Record>(&unknown).expect_err("unknown keys are fatal");
    assert!(error.to_string().contains("unknown field"), "{error}");
}

#[test]
fn a_key_given_twice_is_refused_however_the_record_is_read() {
    // Arrange: two `frontend` keys, each with a value the layout takes.
    let good = line_of(fields("iwata"));
    let twice = good.replace(
        "\"frontend\":\"review\",",
        "\"frontend\":\"review\",\"frontend\":\"serve\",",
    );
    assert_ne!(twice, good);

    // Act: as a stored line, from a file of the store, as text, and from a
    // reader.
    let from_line = Record::from_line(&twice).expect_err("a key is there twice");
    let (_, at, in_the_store, _dir) = malformed(&format!("{twice}\n"));
    let from_text = serde_json::from_str::<Record>(&twice).expect_err("a key is there twice");
    let from_reader =
        serde_json::from_reader::<_, Record>(twice.as_bytes()).expect_err("a key is there twice");

    // Assert: refused each time, naming the key. Neither value is taken.
    assert_eq!(at, 1);
    for message in [
        from_line.to_string(),
        in_the_store,
        from_text.to_string(),
        from_reader.to_string(),
    ] {
        assert!(message.contains("duplicate field `frontend`"), "{message}");
    }
    // The version is a key like any other.
    let two_versions = good.replace("\"v\":2,", "\"v\":2,\"v\":2,");
    assert_ne!(two_versions, good);
    assert!(Record::from_line(&two_versions).is_err());
    let error = serde_json::from_str::<Record>(&two_versions).expect_err("two versions");
    assert!(error.to_string().contains("duplicate field `v`"), "{error}");
}

/// The message of the one malformed line `text` puts in `iwata.jsonl`, with
/// the path and the line the error names.
fn malformed(text: &str) -> (PathBuf, usize, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(dir.path().join("iwata.jsonl"), text).expect("the file writes");
    match records::load_dir(dir.path()).expect_err("the store does not read") {
        StoreError::MalformedLine {
            path,
            line,
            message,
        } => (path, line, message, dir),
        other => panic!("expected a malformed line, got {other}"),
    }
}

fn line_of(fields: RecordFields) -> String {
    serde_json::to_string(&record(fields)).expect("serializes")
}

#[test]
fn a_release_without_re_is_a_loud_read_error_with_the_file_and_the_line() {
    // Arrange: a well-formed accept, then a release whose `re` was removed.
    let release = line_of(fields_of(Label::Release)).replace(&format!("\"{HOLD_ID}\""), "null");
    assert!(release.contains("\"re\":null"));
    let text = format!("{}\n{release}\n", line_of(fields("iwata")));

    // Act
    let (path, line, message, dir) = malformed(&text);

    // Assert
    assert_eq!(path, dir.path().join("iwata.jsonl"));
    assert_eq!(line, 2);
    assert!(message.contains("`re` is required"), "{message}");
    let shown = records::load_dir(dir.path())
        .expect_err("still unreadable")
        .to_string();
    assert!(shown.contains("iwata.jsonl:2:"), "{shown}");
}

#[test]
fn a_v1_record_is_rejected_with_an_error_that_names_the_version() {
    // Arrange: a line a project of format 1 reads.
    let v1 = format!(
        "{{\"v\":1,\"target\":\"fiat:mass_margin\",\"view_hash\":\"{VIEW_HASH}\",\
         \"label\":\"approve\",\"comment\":null,\"approver\":\"iwata\",\"key_id\":\"iwata\",\
         \"timestamp\":\"2026-09-10T08:30:00Z\",\"phase\":\"M3\",\"until\":null,\
         \"policy_hash\":null,\"sig\":\"\"}}\n"
    );
    let v1_dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(v1_dir.path().join("iwata.jsonl"), &v1).expect("the file writes");

    // Act
    let (_, line, message, _dir) = malformed(&v1);

    // Assert: the version, not the first field the layouts disagree on.
    assert_eq!(line, 1);
    assert!(
        message.contains("record version 1 is not supported"),
        "{message}"
    );
    assert!(message.contains("no compatibility"), "{message}");
    // Under format 1 the same file reads as it always did, and a v2 line is
    // what is refused there.
    let loaded = records::load(v1_dir.path(), Format::V1).expect("format 1 reads v1");
    assert!(matches!(&loaded, records::Records::V1(read) if read.len() == 1));
    let v2_dir = tempfile::tempdir().expect("a temporary directory");
    append(v2_dir.path(), &record(fields("iwata"))).expect("the record appends");
    assert!(approvals::load_dir(v2_dir.path()).is_err());
}

#[test]
fn anything_malformed_fails_with_its_line() {
    let good = line_of(fields("iwata"));
    let cases = [
        (
            "a blank line",
            format!("{good}\n\n{good}\n"),
            2,
            "blank line",
        ),
        (
            "an unknown field",
            format!("{}\n", good.replace("\"v\":2,", "\"v\":2,\"note\":1,")),
            1,
            "unknown field",
        ),
        (
            "a missing field",
            format!("{}\n", good.replace("\"frontend\":\"review\",", "")),
            1,
            "missing field `frontend`",
        ),
        (
            "a front end inka does not know",
            format!("{}\n", good.replace("\"review\"", "\"terminal\"")),
            1,
            "unknown variant",
        ),
        ("not JSON", "{\n".to_owned(), 1, "EOF"),
    ];

    for (name, text, expected_line, expected_message) in cases {
        let (_, line, message, _dir) = malformed(&text);
        assert_eq!(line, expected_line, "{name}");
        assert!(message.contains(expected_message), "{name}: {message}");
    }
}

#[test]
fn an_optional_key_left_out_reads_as_null_and_is_the_same_record() {
    // Arrange: the line without the three keys of a signature.
    let whole = line_of(fields("iwata"));
    let short = whole.replace(",\"key_id\":null,\"sig\":null,\"cert\":null", "");
    assert_ne!(short, whole);

    // Act
    let read = Record::from_line(&short).expect("the optional keys may be left out");

    // Assert: the canonical bytes spell them as `null` either way.
    assert_eq!(read, record(fields("iwata")));
    assert_eq!(read.id(), record(fields("iwata")).id());
}

#[test]
fn a_record_must_sit_in_the_file_of_its_approver() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("tanaka.jsonl"),
        format!("{}\n", line_of(fields("iwata"))),
    )
    .expect("the file writes");

    // Act
    let error = records::load_dir(dir.path()).expect_err("the wrong file");

    // Assert
    assert!(matches!(
        error,
        StoreError::ApproverMismatch { line: 1, .. }
    ));
}

#[test]
fn the_records_of_one_operation_are_appended_as_one_piece_in_the_order_given() {
    // Arrange: a file that already holds a record, and does not end in a
    // newline.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let first = record(fields("iwata"));
    fs::write(
        dir.path().join("iwata.jsonl"),
        serde_json::to_string(&first).expect("JSON"),
    )
    .expect("the file writes");
    let hold = record(RecordFields {
        approver: "Iwata".to_owned(),
        ..fields_of(Label::Hold)
    });
    let release = record(fields_of(Label::Release));

    // Act
    records::record(
        &tree(dir.path()),
        dir.path(),
        &[],
        &[hold.clone(), release.clone()],
    )
    .expect("the records append");

    // Assert: one record to a line, in the order given, after what was
    // there, in the file the approver has.
    let line = |record: &Record| serde_json::to_string(record).expect("JSON");
    assert_eq!(
        fs::read_to_string(dir.path().join("iwata.jsonl")).expect("the file"),
        format!("{}\n{}\n{}\n", line(&first), line(&hold), line(&release))
    );
    assert_eq!(entries(dir.path()), ["iwata.jsonl"]);
    assert_eq!(
        records::load_dir(dir.path()).expect("the store loads"),
        vec![first, hold, release]
    );
}

#[test]
fn two_lines_with_the_same_identifier_are_read_as_one_record() {
    // Arrange: a record, the same line again, and the same record signed
    // under two certificates — three identifiers on five lines.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let plain = record(fields("iwata"));
    let signed = record(RecordFields {
        signature: Some(signature()),
        ..fields("iwata")
    });
    let renewed = record(RecordFields {
        signature: Some(Signature {
            cert: "a-renewed-certificate".to_owned(),
            sig: "another-signature".to_owned(),
            ..signature()
        }),
        ..fields("iwata")
    });
    let hold = record(fields_of(Label::Hold));
    for record in [&plain, &signed, &plain, &renewed, &hold] {
        append(dir.path(), record).expect("the record appends");
    }
    let text = fs::read_to_string(dir.path().join("iwata.jsonl")).expect("the file");
    assert_eq!(text.lines().count(), 5, "every line is kept in the file");

    // Act
    let loaded = records::load_dir(dir.path()).expect("the store loads");

    // Assert: each once, the first line of each kept, in stored order.
    assert_eq!(loaded, vec![plain.clone(), signed.clone(), hold.clone()]);

    // Act: the first record is written once more, after everything.
    append(dir.path(), &plain).expect("the record appends");

    // Assert: its line is appended, and it is the same record where it
    // first stood. Writing a record again does not make it the last.
    let text = fs::read_to_string(dir.path().join("iwata.jsonl")).expect("the file");
    assert_eq!(text.lines().count(), 6);
    assert_eq!(
        text.lines().last(),
        Some(serde_json::to_string(&plain).expect("JSON").as_str())
    );
    let loaded = records::load_dir(dir.path()).expect("the store loads");
    assert_eq!(loaded, vec![plain, signed, hold]);
}

#[test]
fn a_store_that_is_not_there_is_empty_and_the_views_beside_the_records_are_not_records() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temporary directory");
    let missing = dir.path().join(RECORDS_DIR);

    // Act & Assert
    assert_eq!(records::load_dir(&missing).expect("no store yet"), []);
    fs::create_dir_all(missing.join(VIEWS_DIR)).expect("the directory creates");
    fs::write(missing.join(VIEWS_DIR).join("x.json"), "not a record").expect("writes");
    fs::write(missing.join("README.md"), "notes").expect("writes");
    assert_eq!(records::load_dir(&missing).expect("only jsonl is read"), []);
}

// --- The name of an approver ----------------------------------------------

#[test]
fn an_email_address_is_an_approver_and_its_records_are_read_back_from_its_file() {
    // Arrange: the approver of someone who logs in with an email address.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let email = "shun.iwata+inka@example-lab.ac.jp";
    let accept = record(fields(email));
    let hold = record(RecordFields {
        approver: email.to_owned(),
        ..fields_of(Label::Hold)
    });

    // Act
    append(dir.path(), &accept).expect("the record appends");
    append(dir.path(), &hold).expect("the record appends");
    let loaded = records::load_dir(dir.path()).expect("the store loads");

    // Assert: one file, named after the address as it is written.
    assert!(dir.path().join(format!("{email}.jsonl")).is_file());
    assert_eq!(loaded, vec![accept, hold]);
    assert_eq!(loaded[0].approver(), email);
}

#[test]
fn a_name_a_record_file_cannot_carry_is_refused_with_the_reason() {
    use inka_core::record::v2::{ApproverNameError, approver_name};

    let cases: [(&str, ApproverNameError, &str); 22] = [
        ("", ApproverNameError::Empty, "it is empty"),
        (".", ApproverNameError::LeadingDot, "it starts with `.`"),
        ("..", ApproverNameError::LeadingDot, "it starts with `.`"),
        (
            ".hidden",
            ApproverNameError::LeadingDot,
            "it starts with `.`",
        ),
        (
            ".staging@example.com",
            ApproverNameError::LeadingDot,
            "it starts with `.`",
        ),
        ("iwata.", ApproverNameError::TrailingDot, "it ends with `.`"),
        ("a/b", ApproverNameError::Character('/'), "it contains `/`"),
        (
            "a\\b",
            ApproverNameError::Character('\\'),
            "it contains `\\\\`",
        ),
        (
            "../etc",
            ApproverNameError::Character('/'),
            "it contains `/`",
        ),
        (
            "shun iwata",
            ApproverNameError::Character(' '),
            "it contains ` `",
        ),
        (
            "iwata ",
            ApproverNameError::Character(' '),
            "it contains ` `",
        ),
        (
            "iwata\n",
            ApproverNameError::Character('\n'),
            "it contains `\\n`",
        ),
        (
            "iwata\u{7}",
            ApproverNameError::Character('\u{7}'),
            "it contains `\\u{7}`",
        ),
        (
            "c:iwata",
            ApproverNameError::Character(':'),
            "it contains `:`",
        ),
        ("a<b", ApproverNameError::Character('<'), "it contains `<`"),
        ("a>b", ApproverNameError::Character('>'), "it contains `>`"),
        (
            "a\"b",
            ApproverNameError::Character('"'),
            "it contains `\\\"`",
        ),
        ("a|b", ApproverNameError::Character('|'), "it contains `|`"),
        ("a?b", ApproverNameError::Character('?'), "it contains `?`"),
        ("a*b", ApproverNameError::Character('*'), "it contains `*`"),
        (
            "岩田@example.com",
            ApproverNameError::Character('岩'),
            "it contains `\\u{5ca9}`",
        ),
        (
            "NUL",
            ApproverNameError::Device,
            "the name of a device on Windows",
        ),
    ];

    for (name, expected, said) in cases {
        // The rule itself, and a record built or read under the name.
        assert_eq!(approver_name(name), Err(expected), "{name:?}");
        let error = error(fields(name));
        assert_eq!(
            error,
            RecordError::InvalidApprover {
                name: name.to_owned(),
                reason: expected
            },
            "{name:?}"
        );
        assert!(error.to_string().contains(said), "{name:?}: {error}");
    }
    // A device name is one with or without an extension, in any case.
    for name in [
        "con",
        "Con.txt",
        "nul.example.com",
        "COM1",
        "lpt9.jsonl",
        "aux.x@y",
    ] {
        assert_eq!(
            approver_name(name),
            Err(ApproverNameError::Device),
            "{name}"
        );
    }
}

#[test]
fn every_name_the_rule_takes_is_a_name_and_case_is_kept_as_written() {
    use inka_core::record::v2::{approver_name, same_name};

    for name in [
        "iwata",
        "Iwata",
        "shun-iwata_2",
        "iwata@example.com",
        "first.last+tag@sub.example.co.jp",
        "console@example.com",
        "nullable",
        "a",
        "_a",
        "+a",
        "@a",
    ] {
        assert_eq!(approver_name(name), Ok(()), "{name}");
    }

    // Two names that differ only in case are one approver, and each record
    // keeps the name as it was entered: nothing is folded, and the
    // identifier covers the name as written.
    let lower = record(fields("iwata@example.com"));
    let upper = record(fields("Iwata@Example.com"));
    assert!(same_name(lower.approver(), upper.approver()));
    assert_eq!(lower.approver(), "iwata@example.com");
    assert_eq!(upper.approver(), "Iwata@Example.com");
    assert_ne!(lower.id(), upper.id());
    // Only the case of ASCII letters is set aside.
    assert!(same_name("IWATA", "iwata"));
    assert!(!same_name("iwata", "iwata2"));
    assert!(!same_name("iwata@example.com", "iwata@example.org"));
    assert!(!same_name("a_b", "a-b"));
}

#[test]
fn a_second_spelling_of_a_name_is_appended_to_the_file_the_approver_has() {
    // Arrange: the approver's first record, under one spelling.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let first = record(fields("alice@example.com"));
    append(dir.path(), &first).expect("the record appends");

    // Act: another under a second spelling, and a third under the first.
    let second = record(RecordFields {
        approver: "Alice@Example.com".to_owned(),
        ..fields_of(Label::Hold)
    });
    let third = record(RecordFields {
        approver: "alice@example.com".to_owned(),
        ..fields_of(Label::Abstain)
    });
    append(dir.path(), &second).expect("the record appends");
    append(dir.path(), &third).expect("the record appends");

    // Assert: one file, named as the name was first entered, holding the
    // three in the order they were written, each with its own spelling.
    assert_eq!(entries(dir.path()), ["alice@example.com.jsonl"]);
    let loaded = records::load_dir(dir.path()).expect("the store loads");
    assert_eq!(loaded, vec![first, second, third]);
    let spelled: Vec<&str> = loaded.iter().map(Record::approver).collect();
    assert_eq!(
        spelled,
        [
            "alice@example.com",
            "Alice@Example.com",
            "alice@example.com"
        ]
    );

    // And the other way round: a file named with capitals takes the small
    // letters.
    let other = tempfile::tempdir().expect("a temporary directory");
    append(other.path(), &record(fields("Bob"))).expect("the record appends");
    append(other.path(), &record(fields("bob"))).expect("the record appends");
    assert!(other.path().join("Bob.jsonl").is_file());
    assert_eq!(entries(other.path()).len(), 1);
    assert_eq!(records::load_dir(other.path()).expect("loads").len(), 2);
}

#[test]
fn two_files_whose_names_differ_only_in_case_are_read_as_one_approver_capitals_first() {
    // Arrange: two files for one approver, written by hand. A file system
    // that does not tell case apart cannot hold them, and there is then
    // nothing to test.
    let dir = tempfile::tempdir().expect("a temporary directory");
    // The record in the file that is read first is the later of the two by
    // its timestamp, by a day: were records put in order of time, at any
    // point, it would come last.
    let small = record(fields("alice@example.com"));
    let capital = record(RecordFields {
        approver: "Alice@Example.com".to_owned(),
        timestamp: "2026-12-08T08:30:00Z".parse().expect("a valid timestamp"),
        ..fields_of(Label::Hold)
    });
    assert!(capital.timestamp().to_string() > small.timestamp().to_string());
    let line = |record: &Record| format!("{}\n", serde_json::to_string(record).expect("JSON"));
    // The small letters are written first, and the later timestamp is in
    // the file that is read first: neither decides the order.
    fs::write(dir.path().join("alice@example.com.jsonl"), line(&small)).expect("writes");
    fs::write(dir.path().join("Alice@Example.com.jsonl"), line(&capital)).expect("writes");
    if entries(dir.path()).len() != 2 {
        return;
    }

    // Act
    let loaded = records::load_dir(dir.path()).expect("two files of one approver are no error");

    // Assert: files in the byte order of their names, capitals before small
    // letters, so the record in the small-letter file is the last one.
    assert_eq!(loaded, vec![capital.clone(), small.clone()]);

    // Act: the approver, whose accept is in the file read last, abstains
    // through the store, under either spelling.
    assert_eq!(small.label(), Label::Accept);
    // Its timestamp is the earliest of the three: it is last because of
    // where it was written, not because of when.
    let third = record(RecordFields {
        approver: "ALICE@example.com".to_owned(),
        timestamp: "2026-12-06T08:30:00Z".parse().expect("a valid timestamp"),
        ..fields_of(Label::Abstain)
    });
    assert!(third.timestamp().to_string() < small.timestamp().to_string());
    append(dir.path(), &third).expect("the record appends");

    // Assert: the abstain is the last record read for the approver, after
    // the accept. It went to the last of the two files in that order, the
    // other is as it was, and no third file is made.
    let loaded = records::load_dir(dir.path()).expect("loads");
    assert_eq!(loaded.last(), Some(&third));
    assert_eq!(loaded, vec![capital.clone(), small.clone(), third.clone()]);
    assert_eq!(entries(dir.path()).len(), 2);
    let last_file = fs::read_to_string(dir.path().join("alice@example.com.jsonl")).expect("reads");
    assert_eq!(last_file, format!("{}{}", line(&small), line(&third)));
    let first_file = fs::read_to_string(dir.path().join("Alice@Example.com.jsonl")).expect("reads");
    assert_eq!(first_file, line(&capital));
}

#[test]
fn a_record_in_a_file_of_another_name_is_still_refused_and_format_1_tells_case_apart() {
    use inka_core::record::{Record as V1, RecordFields as V1Fields};

    // A name that differs by more than case is another approver's.
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("alice@example.org.jsonl"),
        format!("{}\n", line_of(fields("Alice@Example.com"))),
    )
    .expect("the file writes");
    assert!(matches!(
        records::load_dir(dir.path()).expect_err("the wrong file"),
        StoreError::ApproverMismatch { line: 1, .. }
    ));

    // The store of format 1 keeps its rule: `Alice` is not `alice`, in the
    // file check and in the file a record is written to.
    let v1 = |approver: &str| {
        V1::approve(
            V1Fields {
                target: Target::new(Mode::Fiat, "mass_margin").expect("a valid target"),
                view_hash: VIEW_HASH.parse().expect("a valid digest"),
                approver: approver.to_owned(),
                key_id: approver.to_owned(),
                timestamp: "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
                phase: "M3".to_owned(),
                until: None,
                policy_hash: None,
            },
            None,
        )
        .expect("a valid v1 record")
    };
    let one = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        one.path().join("alice.jsonl"),
        format!("{}\n", serde_json::to_string(&v1("Alice")).expect("JSON")),
    )
    .expect("the file writes");
    assert!(matches!(
        approvals::load_dir(one.path()).expect_err("`Alice` is not `alice` under format 1"),
        StoreError::ApproverMismatch { line: 1, .. }
    ));
    let written = tempfile::tempdir().expect("a temporary directory");
    append_v1(written.path(), &v1("alice")).expect("the record appends");
    append_v1(written.path(), &v1("Alice")).expect("the record appends");
    let alice = fs::read_to_string(written.path().join("alice.jsonl")).expect("reads");
    // Where the file system holds both names there are two files; where it
    // does not, the one file is then refused when it is read. Either way
    // nothing was redirected by name.
    if entries(written.path()).len() == 2 {
        assert_eq!(alice.lines().count(), 1);
        assert_eq!(approvals::load_dir(written.path()).expect("loads").len(), 2);
    } else {
        assert!(approvals::load_dir(written.path()).is_err());
    }
}

#[test]
fn a_v1_record_keeps_the_narrower_rule_for_its_approver() {
    use inka_core::record::{Record as V1, RecordError as V1Error, RecordFields as V1Fields};

    // Arrange: what a v1 record is built from, under an email address.
    let fields = |approver: &str| V1Fields {
        target: Target::new(Mode::Fiat, "mass_margin").expect("a valid target"),
        view_hash: VIEW_HASH.parse().expect("a valid digest"),
        approver: approver.to_owned(),
        key_id: "key".to_owned(),
        timestamp: "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
        phase: "M3".to_owned(),
        until: None,
        policy_hash: None,
    };

    // Act & Assert: `@` and `+` are not in a v1 name; what was one still is,
    // a name that starts with `.` included.
    for name in ["iwata@example.com", "iwata+inka"] {
        assert_eq!(
            V1::approve(fields(name), None),
            Err(V1Error::InvalidApprover(name.to_owned()))
        );
    }
    for name in ["iwata", "shun.iwata", ".iwata", "iwata."] {
        assert!(V1::approve(fields(name), None).is_ok(), "{name}");
    }
}

// --- Stored local views ---------------------------------------------------

const INTERFACE: InterfaceHash = InterfaceHash::from_bytes([0x11; 32]);

/// A local view of each kind, in format 2, with entries in both lists where
/// the kind takes them.
fn local_views(deadline: &Deadline) -> Vec<LocalView<'_>> {
    let supporters = ["the cells keep 80 % of their capacity", "  indented\n"];
    let defeaters = ["the test bench overstates the capacity"];
    vec![
        LocalView::objective("the satellite survives", Some(deadline), supporters),
        LocalView::structure("power holds", None, supporters),
        LocalView::bind("checked in CI", None, INTERFACE),
        LocalView::fiat("taken as given", Some(deadline)),
    ]
    .into_iter()
    .map(|local| local.with_defeaters(defeaters).in_format(Format::V2))
    .collect()
}

fn view_path(records_dir: &Path, hash: ViewHash) -> PathBuf {
    let hex = hash.to_string().replace("sha256:", "");
    records_dir.join(VIEWS_DIR).join(format!("{hex}.json"))
}

#[test]
fn recomputing_the_hash_from_a_stored_file_gives_its_name_for_each_kind() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temporary directory");
    let deadline = Deadline {
        until: "M3".to_owned(),
        promote: Some(Mode::Structure),
    };

    for local in local_views(&deadline) {
        let hash = local.view_hash();

        // Act
        store_view(dir.path(), hash, &local.stored()).expect("the view is stored");
        let text = fs::read_to_string(view_path(dir.path(), hash)).expect("the file is there");
        let stored: StoredView = serde_json::from_str(&text).expect("a stored view");

        // Assert: from the file alone.
        assert_eq!(stored.view_hash().expect("a local view"), hash);
        assert_eq!(
            records::load_view(dir.path(), hash).expect("reads"),
            Some(stored)
        );
    }
    assert_eq!(
        fs::read_dir(dir.path().join(VIEWS_DIR))
            .expect("lists")
            .count(),
        4
    );
}

#[test]
fn a_stored_view_has_the_shape_the_documents_give() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temporary directory");
    let deadline = Deadline {
        until: "M3".to_owned(),
        promote: Some(Mode::Bind),
    };
    let comments = inka_core::view::NodeComments {
        block: Some("on the block".to_owned()),
        properties: [
            (
                inka_core::view::Property::Children,
                "on the list".to_owned(),
            ),
            (inka_core::view::Property::Until, "why then".to_owned()),
        ]
        .into(),
        ..Default::default()
    };
    let local = LocalView::structure(
        "  power holds\n",
        Some(&deadline),
        [
            inka_core::hash::ChildContract {
                description: "zeta",
                comment: "last by text",
            },
            "alpha".into(),
        ],
    )
    .with_comments(&comments)
    .with_defeaters(["the eclipse is too long"])
    .in_format(Format::V2);
    let hash = local.view_hash();

    // Act
    store_view(dir.path(), hash, &local.stored()).expect("the view is stored");

    // Assert: normalized text, each list in the order the hash reads it,
    // anchors under the names the v2 layout hashes.
    let text = fs::read_to_string(view_path(dir.path(), hash)).expect("the file is there");
    assert_eq!(
        text,
        r#"{
  "kind": "structure",
  "description": "power holds",
  "deadline": {
    "until": "M3",
    "promote": "bind"
  },
  "comments": {
    "block": "on the block",
    "supporters": "on the list",
    "until": "why then"
  },
  "supporters": [
    {
      "description": "alpha",
      "comment": null
    },
    {
      "description": "zeta",
      "comment": "last by text"
    }
  ],
  "defeaters": [
    {
      "description": "the eclipse is too long",
      "comment": null
    }
  ],
  "interface_hash": null
}
"#
    );
}

/// The names of the files under the stored views of `records_dir`.
fn view_files(records_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(records_dir.join(VIEWS_DIR))
        .expect("lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn the_same_view_is_stored_once_and_nothing_is_left_beside_it() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temporary directory");
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let path = view_path(dir.path(), hash);

    // Act: stored twice.
    store_view(dir.path(), hash, &local.stored()).expect("the view is stored");
    let first = fs::read_to_string(&path).expect("the file is there");
    store_view(dir.path(), hash, &local.stored()).expect("storing again is no error");

    // Assert: one file, as it was, and no file it was written through.
    assert_eq!(fs::read_to_string(&path).expect("still there"), first);
    let name = path
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    assert_eq!(view_files(dir.path()), [name]);
}

#[test]
fn a_file_under_the_name_of_a_view_that_is_not_that_view_is_an_error_and_is_left_alone() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let path = view_path(dir.path(), hash);
    let other = LocalView::fiat("something else", None).in_format(Format::V2);
    let other_text = serde_json::to_string_pretty(&other.stored()).expect("serializes");
    fs::create_dir_all(dir.path().join(VIEWS_DIR)).expect("the directory creates");

    // Cut short, not a view at all, and a whole view of another content.
    for (left_behind, expected) in [
        ("", "it is not a stored local view"),
        ("{\n  \"kind\": \"fi", "it is not a stored local view"),
        ("edited by hand", "it is not a stored local view"),
        (other_text.as_str(), "its content hashes to sha256:"),
    ] {
        fs::write(&path, left_behind).expect("the file writes");

        let error =
            store_view(dir.path(), hash, &local.stored()).expect_err("the file is not the view");

        assert!(
            matches!(&error, StoreError::BrokenView { path: named, .. } if *named == path),
            "{error}"
        );
        let message = error.to_string();
        assert!(message.contains(expected), "{message}");
        assert!(message.contains("nothing was recorded"), "{message}");
        // Not repaired: putting it right is a person's.
        assert_eq!(fs::read_to_string(&path).expect("still there"), left_behind);
        assert_eq!(view_files(dir.path()).len(), 1);
    }
}

#[cfg(unix)]
#[test]
fn a_view_that_could_not_be_written_leaves_no_file_and_is_stored_on_the_next_try() {
    use std::os::unix::fs::PermissionsExt;

    // Arrange: a directory of views nothing can be created in.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let views = dir.path().join(VIEWS_DIR);
    fs::create_dir_all(&views).expect("the directory creates");
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let path = view_path(dir.path(), hash);
    fs::set_permissions(&views, fs::Permissions::from_mode(0o555)).expect("permissions set");
    if fs::write(views.join("probe"), "").is_ok() {
        // Whoever runs this may write anywhere, so the write cannot be made
        // to fail this way.
        fs::remove_file(views.join("probe")).expect("the probe is removed");
        return;
    }

    // Act
    let error = store_view(dir.path(), hash, &local.stored()).expect_err("nothing can be created");

    // Assert: a write error, and nothing under the name of the view.
    assert!(matches!(error, StoreError::Write { .. }), "{error}");
    assert!(!path.exists());
    assert_eq!(view_files(dir.path()), [] as [String; 0]);

    // Act: the same call once the directory takes files.
    fs::set_permissions(&views, fs::Permissions::from_mode(0o755)).expect("permissions set");
    store_view(dir.path(), hash, &local.stored()).expect("the view is stored");

    // Assert: the whole view, under its name.
    let stored: StoredView =
        serde_json::from_str(&fs::read_to_string(&path).expect("the file is there"))
            .expect("a stored view");
    assert_eq!(stored.view_hash().expect("it recomputes"), hash);
    assert_eq!(view_files(dir.path()).len(), 1);
}

/// The stored form of a fiat, to break one way at a time.
fn stored_fiat() -> StoredView {
    LocalView::fiat("taken as given", None)
        .in_format(Format::V2)
        .stored()
}

#[test]
fn a_stored_view_that_no_local_view_gives_does_not_recompute() {
    let interface = Some(format!("sha256:{}", "ab".repeat(32)));
    let entry = || {
        vec![StoredEntry {
            description: "a supporter".to_owned(),
            comment: None,
        }]
    };

    // A bind without the interface hash it is hashed with.
    let bind = StoredView {
        kind: Mode::Bind,
        ..stored_fiat()
    };
    assert_eq!(bind.view_hash(), Err(StoredViewError::InterfaceHash));
    // An interface hash on each kind that has none.
    for kind in [Mode::Fiat, Mode::Objective, Mode::Structure] {
        let view = StoredView {
            kind,
            interface_hash: interface.clone(),
            ..stored_fiat()
        };
        assert_eq!(
            view.view_hash(),
            Err(StoredViewError::InterfaceHash),
            "{kind:?}"
        );
    }
    // A reference for evidence that is not there, on each kind that has
    // none, and beside an interface hash on a bind: a bind has one or the
    // other.
    let reference = || {
        Some(StoredEvidence {
            kind: EvidenceKind::Test,
            reference: "t::shown".to_owned(),
        })
    };
    for kind in [Mode::Fiat, Mode::Objective, Mode::Structure] {
        let view = StoredView {
            kind,
            evidence: reference(),
            ..stored_fiat()
        };
        assert_eq!(
            view.view_hash(),
            Err(StoredViewError::InterfaceHash),
            "{kind:?}"
        );
    }
    let both = StoredView {
        kind: Mode::Bind,
        interface_hash: interface.clone(),
        evidence: reference(),
        ..stored_fiat()
    };
    assert_eq!(both.view_hash(), Err(StoredViewError::InterfaceHash));
    // A bind with the reference alone recomputes, to the hash of its local
    // view.
    let without = StoredView {
        kind: Mode::Bind,
        evidence: reference(),
        ..stored_fiat()
    };
    assert_eq!(
        without.view_hash(),
        Ok(LocalView::bind_without_evidence(
            "taken as given",
            None,
            EvidenceKind::Test,
            "t::shown"
        )
        .in_format(Format::V2)
        .view_hash())
    );
    // Supporters on the two kinds that list none.
    let fiat = StoredView {
        supporters: entry(),
        ..stored_fiat()
    };
    assert_eq!(
        fiat.view_hash(),
        Err(StoredViewError::UnexpectedSupporters(Mode::Fiat))
    );
    let bind = StoredView {
        kind: Mode::Bind,
        supporters: entry(),
        interface_hash: interface.clone(),
        ..stored_fiat()
    };
    assert_eq!(
        bind.view_hash(),
        Err(StoredViewError::UnexpectedSupporters(Mode::Bind))
    );
    // And the same bind without them is a view.
    let bind = StoredView {
        kind: Mode::Bind,
        interface_hash: interface,
        ..stored_fiat()
    };
    assert!(bind.view_hash().is_ok());
}

#[test]
fn a_stored_view_that_does_not_recompute_is_reported_with_the_reason() {
    // Arrange: a fiat's file, given supporters by hand.
    let (dir, path) = project_with_a_stored_view();
    let text = fs::read_to_string(&path).expect("the file is there");
    let edited = text.replace(
        "\"supporters\": []",
        "\"supporters\": [{\"description\": \"a\", \"comment\": null}]",
    );
    assert_ne!(edited, text);
    fs::write(&path, edited).expect("the edit writes");

    // Act
    let findings = records::check(dir.path(), Format::V2);

    // Assert
    assert_eq!(findings.errors.len(), 1, "{findings:?}");
    let message = &findings.errors[0].message;
    assert!(message.contains("a fiat takes no supporters"), "{message}");
}

/// A project directory of format 2 with one stored view, returned with the
/// path of the view's file.
fn project_with_a_stored_view() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let records_dir = dir.path().join(RECORDS_DIR);
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    store_view(&records_dir, hash, &local.stored()).expect("the view is stored");
    let path = view_path(&records_dir, hash);
    (dir, path)
}

#[test]
fn an_intact_store_has_nothing_to_report() {
    let (dir, _) = project_with_a_stored_view();

    assert!(records::check(dir.path(), Format::V2).is_empty());
}

#[test]
fn an_edited_stored_view_is_reported_naming_the_file() {
    // Arrange: one word of the stored text changed.
    let (dir, path) = project_with_a_stored_view();
    let text = fs::read_to_string(&path).expect("the file is there");
    fs::write(&path, text.replace("taken as given", "taken as proven")).expect("the edit writes");

    // Act
    let findings = records::check(dir.path(), Format::V2);

    // Assert
    assert_eq!(findings.errors.len(), 1, "{findings:?}");
    let message = &findings.errors[0].message;
    assert!(message.contains(&path.display().to_string()), "{message}");
    assert!(message.contains("does not match its name"), "{message}");
}

#[test]
fn a_file_among_the_views_that_is_not_a_view_is_reported() {
    // Arrange
    let (dir, path) = project_with_a_stored_view();
    let stray = path.with_file_name("notes.json");
    fs::write(&stray, "{\"kind\":\"fiat\"}").expect("the file writes");
    let wrong = path.with_file_name("anchors.json");
    let text = fs::read_to_string(&path).expect("the file is there");
    fs::write(
        &wrong,
        text.replace("\"comments\": {}", "\"comments\": {\"children\": \"x\"}"),
    )
    .expect("the file writes");

    // Act
    let findings = records::check(dir.path(), Format::V2);

    // Assert: both named; the intact one is not.
    let messages: Vec<&str> = findings
        .errors
        .iter()
        .map(|error| error.message.as_str())
        .collect();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(messages[0].contains("anchors.json"), "{messages:?}");
    assert!(
        messages[0].contains("`children` is not an anchor"),
        "{messages:?}"
    );
    assert!(messages[1].contains("notes.json"), "{messages:?}");
    assert!(
        messages[1].contains("not a stored local view"),
        "{messages:?}"
    );
}

#[test]
fn a_project_of_format_2_with_an_approvals_directory_is_told_the_new_name() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::create_dir(dir.path().join(approvals::APPROVALS_DIR)).expect("the directory creates");

    // Act
    let format_2 = records::check(dir.path(), Format::V2);
    let format_1 = records::check(dir.path(), Format::V1);

    // Assert: a warning, since nothing is wrong with the argument.
    assert!(!format_2.has_errors());
    assert_eq!(format_2.warnings.len(), 1);
    assert!(
        format_2.warnings[0].message.contains("`records/`"),
        "{}",
        format_2.warnings[0].message
    );
    // Under format 1 that directory is the store.
    assert!(format_1.is_empty());
    assert_eq!(records::store_name(Format::V1), "approvals");
    assert_eq!(records::store_name(Format::V2), "records");
}

// --- The served page records through the same store ------------------------

#[test]
fn a_decision_from_the_served_page_is_a_v2_record_that_names_that_front_end() {
    use inka_core::argument::load_argument;
    use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse};

    // Arrange: a project of format 2, and the hash its page shows for `leaf`.
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    fs::write(
        dir.path().join("argument/a.inka"),
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    given\n    ```\n}\n",
    )
    .expect("the argument writes");
    let argument = load_argument(dir.path()).expect("the project loads");
    let leaf = argument.view.node("leaf").expect("leaf is projected");
    let hash = LocalView::of_node(&argument.view, leaf, None)
        .expect("a local view")
        .view_hash();

    // Act
    let response = wire::decide(
        dir.path(),
        "iwata",
        None,
        DecisionRequest {
            target: Some("leaf".to_owned()),
            view_hash: Some(hash.to_string()),
            side: leaf.side,
            decision: DecisionData::Approve { comment: None },
        },
        "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
    );

    // Assert: under `records/`, with its view stored, and counted on the
    // page that is read next.
    assert!(matches!(response, DecisionResponse::Recorded { .. }));
    let records_dir = dir.path().join(RECORDS_DIR);
    let stored = records::load_dir(&records_dir).expect("the store loads");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].label(), Label::Accept);
    assert_eq!(stored[0].frontend(), Frontend::Serve);
    assert_eq!(stored[0].view_hash(), hash);
    assert!(view_path(&records_dir, hash).is_file());
    assert!(!dir.path().join(approvals::APPROVALS_DIR).exists());
    let wire::Page::Argument(snapshot) = wire::page(dir.path(), Some("iwata")) else {
        panic!("the project presents");
    };
    assert!(
        !snapshot.queue.walk.iter().any(|id| id == "leaf"),
        "the approval is read back: {:?}",
        snapshot.queue
    );
}

/// A project of format `format` whose argument is `source`.
fn project_of(format: u8, source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let line = if format == 1 {
        String::new()
    } else {
        format!("format = {format}\n")
    };
    fs::write(
        dir.path().join("inka.toml"),
        format!(
            "[project]\nname = \"t\"\n{line}\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n"
        ),
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    fs::write(dir.path().join("argument/a.inka"), source).expect("the argument writes");
    dir
}

/// An approval of `target` asked for from the page of the project at `root`.
fn approve_from_the_page(root: &Path, target: &str) -> inka_core::wire::DecisionResponse {
    approve_from_the_page_as(root, "iwata", target)
}

/// As [`approve_from_the_page`], by `approver`.
fn approve_from_the_page_as(
    root: &Path,
    approver: &str,
    target: &str,
) -> inka_core::wire::DecisionResponse {
    use inka_core::argument::load_argument;
    use inka_core::wire::{self, DecisionData, DecisionRequest};

    let argument = load_argument(root).expect("the project loads");
    let node = argument.view.node(target).expect("the target is projected");
    let hash = LocalView::of_node(&argument.view, node, None)
        .expect("a local view")
        .view_hash();
    wire::decide(
        root,
        approver,
        None,
        DecisionRequest {
            target: Some(target.to_owned()),
            view_hash: Some(hash.to_string()),
            side: node.side,
            decision: DecisionData::Approve { comment: None },
        },
        "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
    )
}

const TAGGED: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
     fiat leaf #2fa #-legacy {\n    ```\n    given\n    ```\n}\n";

#[test]
fn a_node_with_a_tag_that_is_no_identifier_takes_a_record() {
    use inka_core::wire::DecisionResponse;

    // Arrange: tags the argument may write, one starting with a digit and
    // one with a hyphen.
    let dir = project_of(2, TAGGED);

    // Act
    let response = approve_from_the_page(dir.path(), "leaf");

    // Assert: recorded with both tags, and read back from the store.
    assert!(matches!(response, DecisionResponse::Recorded { .. }));
    let stored = records::load_dir(&dir.path().join(RECORDS_DIR)).expect("the store loads");
    assert_eq!(stored.len(), 1);
    let mut tags = stored[0].tags().to_vec();
    tags.sort();
    assert_eq!(tags, ["-legacy", "2fa"]);
}

#[test]
fn a_decision_whose_view_cannot_be_stored_appends_no_record() {
    use inka_core::wire::DecisionResponse;

    // Arrange: a file under the name of the view `leaf` would store, cut
    // short as a write that failed would have left it.
    let dir = project_of(2, TAGGED);
    let argument = inka_core::argument::load_argument(dir.path()).expect("the project loads");
    let leaf = argument.view.node("leaf").expect("leaf is projected");
    let hash = LocalView::of_node(&argument.view, leaf, None)
        .expect("a local view")
        .view_hash();
    let records_dir = dir.path().join(RECORDS_DIR);
    let path = view_path(&records_dir, hash);
    fs::create_dir_all(records_dir.join(VIEWS_DIR)).expect("the directory creates");
    fs::write(&path, "{\n  \"kind\": \"fi").expect("the file writes");

    // Act
    let response = approve_from_the_page(dir.path(), "leaf");

    // Assert: the failure names the file, and no record names the view.
    let DecisionResponse::Failed { message, .. } = response else {
        panic!("expected a failure to store, got {response:?}");
    };
    assert!(message.contains("does not match its name"), "{message}");
    assert_eq!(
        records::load_dir(&records_dir).expect("the store loads"),
        []
    );
    assert_eq!(
        fs::read_to_string(&path).expect("still there"),
        "{\n  \"kind\": \"fi"
    );

    // Act: the same decision once the file is out of the way.
    fs::remove_file(&path).expect("the file is removed");
    let response = approve_from_the_page(dir.path(), "leaf");

    // Assert
    assert!(matches!(response, DecisionResponse::Recorded { .. }));
    assert_eq!(
        records::load_dir(&records_dir)
            .expect("the store loads")
            .len(),
        1
    );
    assert!(path.is_file());
}

const WITH_AN_ORPHAN: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
     fiat leaf {\n    ```\n    given\n    ```\n}\n\n\
     fiat orphan {\n    ```\n    reached by nothing\n    ```\n}\n";

#[test]
fn a_node_on_neither_side_is_blocked_in_the_queue_of_format_2_and_offered_in_format_1() {
    use inka_core::review::BlockedReason;
    use inka_core::wire::{self, DecisionResponse, ReviewGroup, ReviewState};

    let state_of = |root: &Path| {
        let wire::Page::Argument(snapshot) = wire::page(root, Some("iwata")) else {
            panic!("the project presents");
        };
        let review = |id: &str| {
            snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .expect("the node is on the page")
                .review
                .clone()
        };
        (review("orphan"), review("leaf"), snapshot.queue.clone())
    };

    // Format 2: the orphan is blocked, with the reason; what is on a side
    // is offered as before.
    let two = project_of(2, WITH_AN_ORPHAN);
    let (orphan, leaf, queue) = state_of(two.path());
    assert_eq!(
        orphan,
        Some(ReviewState::Blocked {
            reasons: vec![BlockedReason::OnNeitherSide],
            held_by: Vec::new(),
        })
    );
    assert_eq!(leaf, Some(ReviewState::Unapproved));
    assert_eq!(queue.walk, ["leaf", "root"]);
    assert!(
        queue
            .groups
            .iter()
            .any(|group| group.state == ReviewGroup::Blocked && group.targets == ["orphan"]),
        "{queue:?}"
    );
    // And a decision on it asked for all the same is refused, as it was.
    let response = approve_from_the_page(two.path(), "orphan");
    let DecisionResponse::Refused { message, .. } = response else {
        panic!("expected a refusal, got {response:?}");
    };
    assert!(message.contains("is on neither side"), "{message}");
    assert!(!two.path().join(RECORDS_DIR).exists());

    // Format 1 has no sides: the orphan is offered, and takes a record.
    let one = project_of(1, WITH_AN_ORPHAN);
    let (orphan, _, queue) = state_of(one.path());
    assert_eq!(orphan, Some(ReviewState::Unapproved));
    assert!(queue.walk.iter().any(|id| id == "orphan"), "{queue:?}");
    // A page of format 1 has no holds, and is spelled without their list.
    let sent =
        serde_json::to_string(&wire::page(one.path(), Some("iwata"))).expect("a page serializes");
    assert!(!sent.contains("failing_holds"), "{sent}");
    assert!(matches!(
        approve_from_the_page(one.path(), "orphan"),
        DecisionResponse::Recorded { .. }
    ));
}

/// The identifier of the first hold the page gives on the node `id`.
fn first_hold_on(dir: &Path, id: &str) -> String {
    let inka_core::wire::Page::Argument(page) = inka_core::wire::page(dir, None) else {
        panic!("the project presents");
    };
    page.nodes
        .iter()
        .find(|node| node.id == id)
        .and_then(|node| node.holds.as_ref())
        .and_then(|holds| holds.first())
        .expect("the hold is on the page")
        .id
        .clone()
}

/// What the page of `reviewer` asks of them on the node `id`.
fn review_on(dir: &Path, reviewer: &str, id: &str) -> Option<inka_core::wire::ReviewState> {
    let inka_core::wire::Page::Argument(snapshot) = inka_core::wire::page(dir, Some(reviewer))
    else {
        panic!("the project presents");
    };
    snapshot
        .nodes
        .iter()
        .find(|node| node.id == id)
        .expect("the node is on the page")
        .review
        .clone()
}

#[test]
fn a_session_under_another_spelling_of_the_name_is_shown_its_own_judgements_as_its_own() {
    use inka_core::argument::load_argument;
    use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse, ReviewState};

    // Arrange: `leaf` approved and `other` declined under one spelling.
    let dir = project_of(
        2,
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf, other\n}\n\n\
         fiat leaf {\n    ```\n    given\n    ```\n}\n\n\
         fiat other {\n    ```\n    also given\n    ```\n}\n",
    );
    assert!(matches!(
        approve_from_the_page_as(dir.path(), "alice@example.com", "leaf"),
        DecisionResponse::Recorded { .. }
    ));
    let argument = load_argument(dir.path()).expect("the project loads");
    let other = argument.view.node("other").expect("other is projected");
    let hash = LocalView::of_node(&argument.view, other, None)
        .expect("a local view")
        .view_hash();
    let declined = wire::decide(
        dir.path(),
        "alice@example.com",
        None,
        DecisionRequest {
            target: Some("other".to_owned()),
            view_hash: Some(hash.to_string()),
            side: other.side,
            decision: DecisionData::Decline {
                comment: "not given".to_owned(),
            },
        },
        "2026-12-07T08:31:00Z".parse().expect("a valid timestamp"),
    );
    assert!(matches!(declined, DecisionResponse::Recorded { .. }));
    let review_of = |reviewer: &str, id: &str| review_on(dir.path(), reviewer, id);
    // Their own hold is still one to deal with: placing it is not that.
    let undecided = |state| {
        matches!(
            state,
            Some(ReviewState::OnHold {
                undecided: true,
                ..
            })
        )
    };
    assert!(undecided(review_of("Alice@Example.com", "other")));
    // And abstains on the hold, under the other spelling: the hold is dealt
    // with for that session.
    let hold = first_hold_on(dir.path(), "other");
    let abstained = wire::decide(
        dir.path(),
        "Alice@Example.com",
        None,
        DecisionRequest {
            target: None,
            view_hash: None,
            side: None,
            // A further record on the text they hold: it must say why.
            decision: DecisionData::Abstain {
                comment: Some("it stays until the text changes".to_owned()),
                hold: Some(hold),
            },
        },
        "2026-12-07T08:32:00Z".parse().expect("a valid timestamp"),
    );
    assert!(matches!(abstained, DecisionResponse::Recorded { .. }));

    // Assert: the session of either spelling has approved `leaf` and has
    // dealt with the hold on `other`; it is told of the one and not asked
    // about the other.
    for reviewer in [
        "alice@example.com",
        "Alice@Example.com",
        "ALICE@EXAMPLE.COM",
    ] {
        assert_eq!(review_of(reviewer, "leaf"), None, "{reviewer}");
        assert!(
            matches!(
                review_of(reviewer, "other"),
                Some(ReviewState::OnHold {
                    undecided: false,
                    ..
                })
            ),
            "{reviewer}"
        );
    }
    // A session of another name is asked about both, and shown the name as
    // it was entered on the records.
    assert_eq!(
        review_of("alice@example.org", "leaf"),
        Some(ReviewState::ApprovedByOthers {
            approvers: vec!["alice@example.com".to_owned()]
        })
    );
    let state = review_of("alice@example.org", "other");
    assert!(
        matches!(
            &state,
            Some(ReviewState::OnHold { by, undecided: true }) if by == &["alice@example.com"]
        ),
        "{state:?}"
    );
}

#[test]
fn an_approval_made_on_the_other_side_is_not_shown_as_the_judgement_on_the_node() {
    use inka_core::record::v2::Label;
    use inka_core::wire::{self, DecisionResponse};

    // Arrange: alice accepts `leaf` while the root lists it as a supporter.
    let supporter = "objective root {\n    ```\n    the claim\n    ```\n    supporters:\n        base,\n        leaf\n}\n\n\
                     fiat base {\n    ```\n    the base\n    ```\n}\n\n\
                     fiat leaf {\n    ```\n    given\n    ```\n}\n";
    let dir = project_of(2, supporter);
    assert!(matches!(
        approve_from_the_page_as(dir.path(), "alice", "leaf"),
        DecisionResponse::Recorded { .. }
    ));
    let own = |id: &str| {
        let wire::Page::Argument(snapshot) = wire::page(dir.path(), Some("alice")) else {
            panic!("the project presents");
        };
        let node = snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .expect("the node is on the page");
        (node.own.as_ref().map(|own| own.label), node.review.clone())
    };
    // On the side it was made on, the accept is her judgement on the node.
    assert_eq!(own("leaf"), (Some(Label::Accept), None));

    // Act: the root lists `leaf` as a defeater instead. Its text, and so
    // its view hash, is what it was.
    std::fs::write(
        dir.path().join("argument/a.inka"),
        supporter.replace(
            "    supporters:\n        base,\n        leaf\n",
            "    supporters: base\n    defeaters: leaf\n",
        ),
    )
    .expect("the argument writes");

    // Assert: an accept is no approval on the con side, where counting
    // does not count it. The page shows no judgement of hers on the node,
    // and asks her for one, as the queue does.
    let (label, review) = own("leaf");
    assert_eq!(label, None);
    assert_eq!(review, Some(wire::ReviewState::Unapproved));
}

#[test]
fn a_file_of_the_record_store_is_not_written_beside_the_records() {
    // Arrange: a record, and a file handed over to be written beside it
    // that is a file of the store: where a view would go.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let hold = record(fields_of(Label::Hold));
    let inside = dir.path().join("views").join("anything.json");

    // Act
    let error = records::record_beside(
        &tree(dir.path()),
        dir.path(),
        &[],
        &[hold],
        &[(inside.clone(), b"not a view".to_vec())],
    )
    .expect_err("the store is written by the records alone");

    // Assert: refused before anything is written.
    assert!(
        matches!(&error, StoreError::InTheStore { path } if *path == inside),
        "{error}"
    );
    assert_eq!(fs::read_dir(dir.path()).expect("lists").count(), 0);
}

// --- Through the storage interface ------------------------------------------

/// The records directory of the projects held in memory. Nothing is on
/// disk.
fn in_memory_store() -> &'static Path {
    Path::new("project/records")
}

/// The text of the file at `path` in `storage` right now.
fn held(storage: &InMemory, path: &Path) -> Option<String> {
    storage
        .get(path)
        .map(|content| String::from_utf8(content).expect("text"))
}

fn line(record: &Record) -> String {
    format!("{}\n", serde_json::to_string(record).expect("JSON"))
}

#[test]
fn a_record_written_between_the_check_and_the_append_stops_the_append() {
    // Arrange: a store that was checked, and the state held as it was then.
    let storage = InMemory::new();
    let dir = in_memory_store();
    let first = record(fields("iwata"));
    records::append(&storage, dir, &first).expect("the record appends");
    records::load_dir_with(dir, &storage).expect("the store is checked");
    let checked = Pinned::new(&storage);

    // Act: another operation records through the same storage, and then
    // the one that checked writes.
    let meanwhile = record(fields("tanaka"));
    records::append(&storage, dir, &meanwhile).expect("the other record appends");
    let late = record(fields_of(Label::Hold));
    let error = records::append(&checked, dir, &late).expect_err("the store has changed");

    // Assert: told what changed, and nothing of it is written.
    assert!(matches!(error, StoreError::Changed { .. }), "{error}");
    assert!(
        error
            .to_string()
            .ends_with("changed after it was read; nothing was recorded"),
        "{error}"
    );
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), Some(line(&first)));
    assert_eq!(
        records::load_dir_with(dir, &storage).expect("the store loads"),
        vec![first, meanwhile]
    );
}

#[test]
fn two_first_records_of_one_approver_under_two_spellings_do_not_make_two_files() {
    // Arrange: two operations check the same empty store, each for a first
    // record of the same approver, entered in two ways.
    let storage = InMemory::new();
    let dir = in_memory_store();
    records::load_dir_with(dir, &storage).expect("an empty store is checked");
    let one = Pinned::new(&storage);
    let other = Pinned::new(&storage);
    let small = record(fields("alice@example.com"));
    let capital = record(RecordFields {
        approver: "Alice@Example.com".to_owned(),
        ..fields_of(Label::Hold)
    });

    // Act: both write.
    records::append(&one, dir, &small).expect("the first to write makes the file");
    let error = records::append(&other, dir, &capital)
        .expect_err("the directory is not what the second chose its file from");

    // Assert: one file. The second found the store changed and wrote
    // nothing; it did not make a file of its own beside the first.
    assert!(matches!(error, StoreError::Changed { .. }), "{error}");
    assert_eq!(
        held(&storage, &dir.join("alice@example.com.jsonl")),
        Some(line(&small))
    );
    assert_eq!(held(&storage, &dir.join("Alice@Example.com.jsonl")), None);

    // Act: the second tries again, on the store as it is now.
    records::load_dir_with(dir, &storage).expect("the store is checked");
    records::append(&Pinned::new(&storage), dir, &capital).expect("the record appends");

    // Assert: appended to the file the approver has, under the name as it
    // was entered.
    assert_eq!(
        held(&storage, &dir.join("alice@example.com.jsonl")),
        Some(format!("{}{}", line(&small), line(&capital)))
    );
    assert_eq!(held(&storage, &dir.join("Alice@Example.com.jsonl")), None);
    assert_eq!(
        records::load_dir_with(dir, &storage).expect("the store loads"),
        vec![small, capital]
    );
}

#[test]
fn a_view_and_its_record_are_written_together_and_a_stored_view_is_never_written_again() {
    // Arrange
    let storage = InMemory::new();
    let dir = in_memory_store();
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let stored = local.stored();
    let view_path = view_path(dir, hash);
    // The record names the view it is written with.
    let first = record(RecordFields {
        view_hash: hash,
        ..fields("iwata")
    });

    // Act: one operation, a view and the record made on it.
    records::record(
        &storage,
        dir,
        &[(hash, &stored)],
        std::slice::from_ref(&first),
    )
    .expect("the view and the record are written");

    // Assert: both are there, and they are linked: the view is found by
    // the hash the persisted record names, and recomputes to it.
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), Some(line(&first)));
    let persisted = records::load_dir_with(dir, &storage).expect("the store loads");
    assert_eq!(persisted, std::slice::from_ref(&first));
    let named = persisted[0].view_hash();
    let written =
        held(&storage, &self::view_path(dir, named)).expect("the view the record names is stored");
    assert_eq!(
        serde_json::from_str::<StoredView>(&written)
            .expect("a stored view")
            .view_hash()
            .expect("it recomputes"),
        named
    );

    // Act: the same view under the same name, spelled another way by hand,
    // and a second record on it.
    let by_hand = serde_json::to_string(&stored).expect("JSON");
    assert_ne!(by_hand, written);
    storage.put(&view_path, by_hand.clone());
    let fresh = InMemory::new();
    for path in [view_path.clone(), dir.join("iwata.jsonl")] {
        fresh.put(&path, storage.get(&path).expect("the file is there"));
    }
    let second = record(RecordFields {
        view_hash: hash,
        ..fields_of(Label::Hold)
    });
    records::record(
        &fresh,
        dir,
        &[(hash, &stored)],
        std::slice::from_ref(&second),
    )
    .expect("the view is the one stored");

    // Assert: the record is appended, and the view is as it was, byte for
    // byte: it holds this view, and a stored view is not written again.
    assert_eq!(held(&fresh, &view_path), Some(by_hand));
    assert_eq!(
        held(&fresh, &dir.join("iwata.jsonl")),
        Some(format!("{}{}", line(&first), line(&second)))
    );
}

#[test]
fn a_view_that_does_not_hash_to_the_name_it_is_given_is_not_published() {
    // Arrange: an empty store, the hash of one view, and another view.
    let storage = InMemory::new();
    let dir = in_memory_store();
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let other = LocalView::fiat("something else", None)
        .in_format(Format::V2)
        .stored();
    let entry = record(RecordFields {
        view_hash: hash,
        ..fields("iwata")
    });

    // Act: the pair is handed over, with a record and without.
    let with_a_record = records::record(
        &storage,
        dir,
        &[(hash, &other)],
        std::slice::from_ref(&entry),
    )
    .expect_err("the view is not the one the hash names");
    let alone = records::store_view(&storage, dir, hash, &other)
        .expect_err("the view is not the one the hash names");

    // Assert: refused, and nothing is written — a view published under a
    // name it does not hash to would never be replaced.
    for error in [&with_a_record, &alone] {
        assert!(
            matches!(error, StoreError::MismatchedView { path, .. } if *path == view_path(dir, hash)),
            "{error}"
        );
        assert!(
            error.to_string().contains("its content hashes to sha256:"),
            "{error}"
        );
    }
    assert_eq!(held(&storage, &view_path(dir, hash)), None);
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), None);

    // What is no local view at all is refused the same way: a bind without
    // the interface hash it is hashed with.
    let invalid = StoredView {
        kind: Mode::Bind,
        ..local.stored()
    };
    let error = records::record(
        &storage,
        dir,
        &[(hash, &invalid)],
        std::slice::from_ref(&entry),
    )
    .expect_err("it is not a local view");
    assert!(
        matches!(&error, StoreError::MismatchedView { .. }),
        "{error}"
    );
    assert!(
        error.to_string().contains("it is not a local view"),
        "{error}"
    );
    assert_eq!(held(&storage, &view_path(dir, hash)), None);
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), None);

    // One wrong view among several stops them all.
    let second = LocalView::fiat("a second view", None).in_format(Format::V2);
    let error = records::record(
        &storage,
        dir,
        &[(second.view_hash(), &second.stored()), (hash, &other)],
        std::slice::from_ref(&entry),
    )
    .expect_err("one of the views is wrong");
    assert!(
        matches!(error, StoreError::MismatchedView { .. }),
        "{error}"
    );
    assert_eq!(held(&storage, &view_path(dir, second.view_hash())), None);

    // The right pair is taken.
    records::record(
        &storage,
        dir,
        &[(hash, &local.stored())],
        std::slice::from_ref(&entry),
    )
    .expect("the view hashes to its name");
    assert!(held(&storage, &view_path(dir, hash)).is_some());
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), Some(line(&entry)));
}

#[test]
fn a_file_under_the_name_of_a_view_that_is_not_that_view_stops_the_record_too() {
    // Arrange: under the name of the view, another view.
    let storage = InMemory::new();
    let dir = in_memory_store();
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let view_path = view_path(dir, hash);
    let other = LocalView::fiat("something else", None)
        .in_format(Format::V2)
        .stored();
    let other_text = serde_json::to_string_pretty(&other).expect("JSON");
    storage.put(&view_path, other_text.clone());

    // Act
    let error = records::record(
        &storage,
        dir,
        &[(hash, &local.stored())],
        &[record(fields("iwata"))],
    )
    .expect_err("the file is not the view");

    // Assert: said, the file left as it is, and no record written.
    assert!(
        matches!(&error, StoreError::BrokenView { path, .. } if *path == view_path),
        "{error}"
    );
    assert_eq!(held(&storage, &view_path), Some(other_text));
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), None);
}

#[test]
fn a_view_that_appears_between_the_check_and_the_write_stops_the_write() {
    // Arrange: a store that was checked with no view in it.
    let storage = InMemory::new();
    let dir = in_memory_store();
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let view_path = view_path(dir, hash);
    records::load_dir_with(dir, &storage).expect("the store is checked");
    let checked = Pinned::new(&storage);

    // Act: someone else puts a file under the name of the view, and then
    // the operation that checked writes.
    storage.put(&view_path, "put there by another writer");
    let error = records::record(
        &checked,
        dir,
        &[(hash, &local.stored())],
        &[record(fields("iwata"))],
    )
    .expect_err("the file was not there when the store was checked");

    // Assert: the file is not written over — whatever it holds, it is not
    // this operation's to replace — and no record is written. Here it is
    // read first and found not to be the view; had it not been read, the
    // listing of the views the check took would have stopped the write.
    assert!(
        matches!(
            error,
            StoreError::BrokenView { .. } | StoreError::Changed { .. }
        ),
        "{error}"
    );
    assert_eq!(
        held(&storage, &view_path).as_deref(),
        Some("put there by another writer")
    );
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), None);

    // The same when what appears is another view altogether: the listing
    // of the views is part of what the write is conditional on.
    let storage = InMemory::new();
    records::load_dir_with(dir, &storage).expect("the store is checked");
    let checked = Pinned::new(&storage);
    storage.put(dir.join(VIEWS_DIR).join("another.json"), "{}");
    let error = records::record(
        &checked,
        dir,
        &[(hash, &local.stored())],
        &[record(fields("iwata"))],
    )
    .expect_err("the views are not what was checked");
    assert!(matches!(error, StoreError::Changed { .. }), "{error}");
    assert_eq!(held(&storage, &view_path), None);
    assert_eq!(held(&storage, &dir.join("iwata.jsonl")), None);
}

/// A project of format 2 held in memory under `project`: `root` rests on
/// `leaf`.
fn project_in_memory() -> InMemory {
    let storage = InMemory::new();
    storage.put(
        "project/inka.toml",
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
    );
    storage.put(
        "project/argument/a.inka",
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    given\n    ```\n}\n",
    );
    storage
}

/// Decides on `leaf` in the project of `storage` as `iwata`, after the
/// project and its store were read through it and `meanwhile` ran.
fn approve_leaf_after(
    storage: &InMemory,
    meanwhile: impl FnOnce(),
) -> Result<inka_core::record::Record, inka_core::review::DecideError> {
    use inka_core::argument::load_argument_with;
    use inka_core::review::{self, Decision, Reviewer};

    let project = Path::new("project");
    let argument = load_argument_with(project, storage).expect("the project loads");
    let store = records::store_dir(project, argument.view.format);
    review::check_store(&store, argument.view.format, storage).expect("the store reads");
    let reviewer = Reviewer {
        storage,
        approvals_dir: &store,
        approver: "iwata",
        key_id: None,
        phase: &argument.manifest.phases.current,
        frontend: Frontend::Review,
    };
    meanwhile();
    review::decide(
        &reviewer,
        &argument.view,
        &argument.evidence,
        "leaf",
        None,
        Decision::Approve { comment: None },
        "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
    )
}

#[test]
fn a_decision_of_format_2_is_one_conditional_write_of_its_view_and_its_record() {
    use inka_core::review::DecideError;

    let store = in_memory_store();
    let views = |storage: &InMemory| {
        inka_core::storage::ReadText::list(storage, &store.join(VIEWS_DIR))
            .map_or(0, |entries| entries.len())
    };

    // Nothing in between: the view and the record are both written.
    let storage = project_in_memory();
    approve_leaf_after(&storage, || {}).expect("the decision is recorded");
    assert_eq!(views(&storage), 1);
    let written = held(&storage, &store.join("iwata.jsonl")).expect("the record file");
    assert_eq!(written.lines().count(), 1);

    // A record by someone else lands after the store was read: nothing is
    // written, neither the record nor the view it would have named.
    let storage = project_in_memory();
    let theirs = line(&record(fields("tanaka")));
    let error = approve_leaf_after(&storage, || {
        storage.put(store.join("tanaka.jsonl"), theirs.clone());
    })
    .expect_err("the store is not the one the decision was made beside");
    assert!(
        matches!(error, DecideError::Store(StoreError::Changed { .. })),
        "{error}"
    );
    assert_eq!(held(&storage, &store.join("iwata.jsonl")), None);
    assert_eq!(views(&storage), 0);
    assert_eq!(held(&storage, &store.join("tanaka.jsonl")), Some(theirs));

    // The argument is edited after it was read: the same.
    let storage = project_in_memory();
    let error = approve_leaf_after(&storage, || {
        storage.put(
            "project/argument/a.inka",
            "objective root {\n    ```\n    another claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    given\n    ```\n}\n",
        );
    })
    .expect_err("the project is not the one that was read");
    assert!(
        matches!(error, DecideError::Store(StoreError::Changed { .. })),
        "{error}"
    );
    assert_eq!(held(&storage, &store.join("iwata.jsonl")), None);
    assert_eq!(views(&storage), 0);
}

#[test]
fn a_write_to_a_working_tree_leaves_only_the_files_of_the_store_and_the_lock() {
    // Arrange & Act: a view and a record, through a working tree.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let records_dir = dir.path().join(RECORDS_DIR);
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let written = record(RecordFields {
        view_hash: hash,
        ..fields("iwata")
    });
    records::record(
        &WorkingTree::new(dir.path()),
        &records_dir,
        &[(hash, &local.stored())],
        std::slice::from_ref(&written),
    )
    .expect("the view and the record are written");

    // Assert: the record names a view that is stored, and it is that view.
    let persisted = records::load_dir(&records_dir).expect("the store loads");
    assert_eq!(persisted, [written]);
    let named = persisted[0].view_hash();
    let view = records::load_view(&records_dir, named)
        .expect("the view reads")
        .expect("the view the record names is stored");
    assert_eq!(view, local.stored());
    assert_eq!(view.view_hash().expect("it recomputes"), named);

    // The lock in the root of the project, the record file, the view, and
    // no file a write was staged in.
    let mut root: Vec<String> = fs::read_dir(dir.path())
        .expect("lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    root.sort();
    assert_eq!(root, [LOCK_FILE, RECORDS_DIR]);
    assert_eq!(entries(&records_dir), ["iwata.jsonl", VIEWS_DIR]);
    assert_eq!(view_files(&records_dir).len(), 1);
    // A reader of the project sees neither the lock nor anything else that
    // is not a record.
    assert_eq!(records::load_dir(&records_dir).expect("loads").len(), 1);
}

// --- Golden vectors -------------------------------------------------------

/// One frozen vector: a stored line, the canonical bytes it reduces to, and
/// the identifier those hash to.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vector {
    line: String,
    canonical: String,
    id: String,
}

fn vectors() -> Vec<(PathBuf, Vector)> {
    let dir = golden_dir().join("record/v2");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{} should be readable: {error}", dir.display()))
        .map(|entry| entry.expect("a directory entry should be readable").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).expect("a vector reads");
            let vector =
                toml::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            (path, vector)
        })
        .collect()
}

#[test]
fn every_recorded_vector_still_reads_writes_and_reduces_to_its_recorded_values() {
    let vectors = vectors();
    assert!(
        !vectors.is_empty(),
        "the v2 layout should be frozen by vectors"
    );

    for (path, vector) in &vectors {
        let name = path.display();

        // Act
        let record = Record::from_line(&vector.line)
            .unwrap_or_else(|error| panic!("{name}: the line should read: {error}"));

        // Assert
        assert_eq!(
            serde_json::to_string(&record).expect("serializes"),
            vector.line,
            "{name}: a record is written back as it was stored"
        );
        assert_eq!(
            String::from_utf8(record.canonical_bytes()).expect("UTF-8"),
            vector.canonical,
            "{name}: the canonical bytes are frozen"
        );
        assert_eq!(record.id().to_string(), vector.id, "{name}: the identifier");
    }
}

#[test]
fn the_vector_set_covers_every_label_a_signed_record_and_a_reference_to_a_hold() {
    // Arrange & Act
    let records: Vec<Record> = vectors()
        .iter()
        .map(|(_, vector)| Record::from_line(&vector.line).expect("the line reads"))
        .collect();

    // Assert
    for label in LABELS {
        assert!(
            records.iter().any(|record| record.label() == label),
            "{label:?}"
        );
    }
    assert!(records.iter().any(|record| record.signature().is_some()));
    assert!(records.iter().any(|record| record.signature().is_none()));
    // Each `re` names a recorded hold by its identifier.
    let holds: Vec<RecordId> = records
        .iter()
        .filter(|record| record.label() == Label::Hold)
        .map(Record::id)
        .collect();
    let referring: Vec<&Record> = records.iter().filter(|r| r.re().is_some()).collect();
    assert_eq!(referring.len(), 2, "a release and an abstain on a hold");
    for record in referring {
        assert!(holds.contains(&record.re().expect("checked")));
    }
    // Two vectors are one record under two certificates.
    let mut ids: Vec<RecordId> = records.iter().map(Record::id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), records.len() - 1);
}

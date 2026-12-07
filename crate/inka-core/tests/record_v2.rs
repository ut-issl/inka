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
use inka_core::hash::{InterfaceHash, LocalView, StoredView, ViewHash};
use inka_core::manifest::Format;
use inka_core::record::Target;
use inka_core::record::v2::{
    Frontend, Label, Record, RecordError, RecordFields, RecordId, Signature,
};
use inka_core::records::{self, RECORDS_DIR, VIEWS_DIR};
use inka_core::view::{Deadline, Mode};
use serde::Deserialize;

mod common;
use common::golden_dir;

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
            records::append(dir.path(), &original).expect("the record appends");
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
    for label in [Label::Accept, Label::Resolved, Label::Hold] {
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
fn a_hold_and_a_release_must_say_why() {
    for label in [Label::Hold, Label::Release] {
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
    assert_eq!(loaded.counted.len(), 1);
    assert_eq!(loaded.uncounted, []);
    let v2_dir = tempfile::tempdir().expect("a temporary directory");
    records::append(v2_dir.path(), &record(fields("iwata"))).expect("the record appends");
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
        records::append(dir.path(), record).expect("the record appends");
    }
    let text = fs::read_to_string(dir.path().join("iwata.jsonl")).expect("the file");
    assert_eq!(text.lines().count(), 5, "every line is kept in the file");

    // Act
    let loaded = records::load_dir(dir.path()).expect("the store loads");

    // Assert: each once, the first line of each kept, in stored order.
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

#[test]
fn the_counting_rule_of_this_stage_reads_approvals_and_holds_and_names_the_rest() {
    // Arrange: one record of each label.
    let dir = tempfile::tempdir().expect("a temporary directory");
    for label in LABELS {
        records::append(dir.path(), &record(fields_of(label))).expect("the record appends");
    }

    // Act
    let loaded = records::load(dir.path(), Format::V2).expect("the store loads");

    // Assert: an accept and a resolved as approvals, a hold as a decline
    // with its comment; an abstain and a release apart, not dropped.
    let counted: Vec<(inka_core::record::Label, Option<&str>)> = loaded
        .counted
        .iter()
        .map(|record| (record.label(), record.comment()))
        .collect();
    assert_eq!(
        counted,
        [
            (inka_core::record::Label::Approve, None),
            (inka_core::record::Label::Approve, None),
            (
                inka_core::record::Label::Decline,
                Some("the margin math is wrong")
            ),
        ]
    );
    let uncounted: Vec<Label> = loaded.uncounted.iter().map(Record::label).collect();
    assert_eq!(uncounted, [Label::Abstain, Label::Release]);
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
    records::append(dir.path(), &accept).expect("the record appends");
    records::append(dir.path(), &hold).expect("the record appends");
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
fn every_name_the_rule_takes_is_a_name_and_case_is_not_folded() {
    use inka_core::record::v2::approver_name;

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

    // Two names that differ only in case are two approvers, with a file
    // each where the file system tells them apart.
    let lower = record(fields("iwata@example.com"));
    let upper = record(fields("Iwata@Example.com"));
    assert_ne!(lower.approver(), upper.approver());
    assert_ne!(lower.id(), upper.id());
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
        records::store_view(dir.path(), hash, &local.stored()).expect("the view is stored");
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
    records::store_view(dir.path(), hash, &local.stored()).expect("the view is stored");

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

#[test]
fn the_same_view_is_stored_once_and_a_stored_file_is_never_rewritten() {
    // Arrange
    let dir = tempfile::tempdir().expect("a temporary directory");
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    let path = view_path(dir.path(), hash);

    // Act: stored twice.
    records::store_view(dir.path(), hash, &local.stored()).expect("the view is stored");
    let first = fs::read_to_string(&path).expect("the file is there");
    records::store_view(dir.path(), hash, &local.stored()).expect("storing again is no error");

    // Assert: one file, as it was.
    assert_eq!(fs::read_to_string(&path).expect("still there"), first);
    assert_eq!(
        fs::read_dir(dir.path().join(VIEWS_DIR))
            .expect("lists")
            .count(),
        1
    );
    // Not even a file someone edited is written over: reporting it is the
    // check's business, and putting it right is a person's.
    fs::write(&path, "edited by hand").expect("the edit writes");
    records::store_view(dir.path(), hash, &local.stored()).expect("the file is left alone");
    assert_eq!(
        fs::read_to_string(&path).expect("still there"),
        "edited by hand"
    );
}

/// A project directory of format 2 with one stored view, returned with the
/// path of the view's file.
fn project_with_a_stored_view() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let records_dir = dir.path().join(RECORDS_DIR);
    let local = LocalView::fiat("taken as given", None).in_format(Format::V2);
    let hash = local.view_hash();
    records::store_view(&records_dir, hash, &local.stored()).expect("the view is stored");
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
            target: "leaf".to_owned(),
            view_hash: hash.to_string(),
            decision: DecisionData::Approve { comment: None },
        },
        "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
    );

    // Assert: under `records/`, with its view stored, and counted on the
    // page that is read next.
    assert_eq!(response, DecisionResponse::Recorded);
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

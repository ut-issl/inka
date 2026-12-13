//! The record v3 of a project of format 3: records on nodes and on parts of
//! the policy, written and read back, the versions of the policy stored
//! beside them, and the frozen v3 record vectors.
//!
//! The golden half replays `tests/golden/record/v3/`: each vector freezes
//! one stored line, the canonical bytes it reduces to and its identifier,
//! all three computed from the text of the specification by a program other
//! than inka. The directory is append-only, guarded in CI, and a failure is
//! never fixed by updating a file.

use std::fs;
use std::path::PathBuf;

use inka_core::argument::{Argument, load_argument};
use inka_core::identity::{Device, Issuers, Provider, Signer, test_issuer};
use inka_core::manifest::Format;
use inka_core::policy::canonical::version_hash;
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Label, Record, RecordError, RecordFields};
use inka_core::record::v3::{Part, PartFields, PartRecord, Recorded};
use inka_core::recording::{self, Operation, PartOperation};
use inka_core::records::{self, POLICIES_DIR, RECORDS_DIR, Records, StoreError};
use inka_core::review::{DecideError, Reviewer};
use inka_core::storage::WorkingTree;
use serde::Deserialize;

mod common;
use common::format2::{Project, fiat};
use common::golden_dir;

/// A policy with a part of every kind: a role, `phases`, `current`, rules,
/// and the list.
const POLICY: &str = "role chief { iwata, sato }\n\nphases { pdr, cdr }\ncurrent pdr\n\n\
                      accept policy {\n    require: role(chief)\n}\n\n\
                      accept fiat * {\n    require: any(1)\n}\n";

/// A project of format 3 whose policy is `policy`, when there is one.
fn format_3(policy: Option<&str>) -> Project {
    let project = Project::new(&[
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n".to_owned(),
        fiat("leaf", "the leaf"),
    ]);
    let dir = project.dir.path();
    let section = if policy.is_some() {
        "\n[policy]\nfile = \"project.inkapolicy\"\n"
    } else {
        ""
    };
    fs::write(
        dir.join("inka.toml"),
        format!(
            "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n[evidence]\n\
             files = [\"evidence.json\"]\n{section}"
        ),
    )
    .expect("the manifest writes");
    if let Some(text) = policy {
        fs::write(dir.join("project.inkapolicy"), text).expect("the policy writes");
    }
    project
}

fn argument(project: &Project) -> Argument {
    load_argument(project.dir.path())
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
}

fn instant(second: u32) -> Timestamp {
    format!("2026-12-11T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

/// A device that signs as `iwata`, under a certificate of the test issuer.
fn iwata() -> Device {
    let key = test_issuer::device_key(4);
    let certificate = test_issuer::Grant {
        reviewer: "iwata",
        provider: Provider::GitHub,
        account: "1001",
        display_name: "Iwata",
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::current());
    Device::new(key, certificate, Issuers::shipped(), 0).expect("the device signs")
}

/// Applies `operation` on a node for `approver`, signing with `device` when
/// given.
fn on_node(
    project: &Project,
    approver: &str,
    device: Option<&Device>,
    operation: Operation,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    let argument = argument(project);
    let store = project.store();
    let storage = WorkingTree::new(project.dir.path());
    let reviewer = Reviewer {
        storage: &storage,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy: argument.policy.as_ref(),
        frontend: Frontend::Review,
        issuers: Issuers::shipped(),
        device,
    };
    recording::apply(
        &reviewer,
        &argument.view,
        &argument.evidence,
        None,
        operation,
        instant(second),
    )
}

/// Applies `operation` on a part of the policy for `approver`, signing with
/// `device` when given, as a record that replaces `replaces`.
fn on_part(
    project: &Project,
    approver: &str,
    device: Option<&Device>,
    operation: PartOperation,
    replaces: Option<inka_core::hash::ViewHash>,
    second: u32,
) -> Result<PartRecord, DecideError> {
    let argument = argument(project);
    let store = project.store();
    let storage = WorkingTree::new(project.dir.path());
    let reviewer = Reviewer {
        storage: &storage,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy: argument.policy.as_ref(),
        frontend: Frontend::Browser,
        issuers: Issuers::shipped(),
        device,
    };
    recording::apply_on_part(&reviewer, operation, replaces, instant(second))
}

fn accept_part(part: &str) -> PartOperation {
    PartOperation::Accept {
        part: part.to_owned(),
        comment: None,
    }
}

fn load(project: &Project) -> Records {
    records::load(&project.store(), Format::V3, Issuers::shipped()).expect("the store loads")
}

#[test]
fn records_on_nodes_and_on_every_kind_of_part_are_written_and_read_back_unchanged() {
    // Arrange
    let project = format_3(Some(POLICY));
    let device = iwata();
    let policy = argument(&project).policy.expect("the project has a policy");
    let parts: Vec<String> = policy.parts.iter().map(|part| part.name.clone()).collect();
    assert_eq!(
        parts,
        [
            "role:chief",
            "phases",
            "current",
            "rule:accept fiat *",
            "rule:accept policy",
            "list"
        ]
    );

    // Act: an unsigned and a signed record on a node and on each part.
    let mut nodes = Vec::new();
    nodes.extend(
        on_node(
            &project,
            "sato",
            None,
            Operation::Accept {
                target: "leaf".to_owned(),
                comment: None,
            },
            1,
        )
        .expect("an unsigned accept is recorded"),
    );
    nodes.extend(
        on_node(
            &project,
            "iwata",
            Some(&device),
            Operation::Hold {
                target: "root".to_owned(),
                comment: Some("the claim is too broad".to_owned()),
            },
            2,
        )
        .expect("a signed hold is recorded"),
    );
    let mut on_parts = Vec::new();
    for (index, part) in (10..).zip(&parts) {
        on_parts.push(
            on_part(&project, "sato", None, accept_part(part), None, index)
                .expect("an unsigned accept on a part is recorded"),
        );
        on_parts.push(
            on_part(
                &project,
                "iwata",
                Some(&device),
                PartOperation::Hold {
                    part: part.clone(),
                    comment: Some("not yet".to_owned()),
                },
                Some(policy.version),
                index + 10,
            )
            .expect("a signed hold on a part is recorded"),
        );
    }

    // Assert: what the store reads back is what was written, in the order
    // of the files and their lines; the signed ones verified.
    let read = load(&project);
    let Records::V3 {
        nodes: read_nodes,
        parts: read_parts,
    } = &read
    else {
        panic!("a store of format 3 reads records v3: {read:?}");
    };
    let mut expected_nodes = nodes.clone();
    expected_nodes.sort_by_key(|record| record.approver() != "iwata");
    assert_eq!(read_nodes, &expected_nodes);
    let mut expected_parts = on_parts.clone();
    expected_parts.sort_by_key(|record| record.reviewer() != "iwata");
    assert_eq!(read_parts, &expected_parts);
    assert!(read_nodes.iter().all(|record| record.version() == 3));
    for record in read_parts {
        assert_eq!(record.signer().is_some(), record.reviewer() == "iwata");
    }
    let kinds: Vec<&Part> = read_parts.iter().map(PartRecord::part).collect();
    for kind in [
        Part::Role("chief".to_owned()),
        Part::Phases,
        Part::Current,
        Part::List,
        Part::Rule("accept fiat *".to_owned()),
    ] {
        assert!(kinds.contains(&&kind), "{kind}");
    }
    // Each line of the files is the record written, as it serializes.
    let lines = fs::read_to_string(project.store().join("sato.jsonl")).expect("sato's file");
    for line in lines.lines() {
        let recorded = Recorded::from_line(line).expect("a record v3");
        assert_eq!(serde_json::to_string(&recorded).expect("serializes"), line);
    }
}

#[test]
fn a_record_on_a_node_names_the_version_in_the_file_and_its_current_phase() {
    // Arrange
    let project = format_3(Some(POLICY));
    let version = argument(&project).policy.expect("a policy").version;

    // Act
    let written = on_node(
        &project,
        "sato",
        None,
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
        },
        1,
    )
    .expect("recorded");

    // Assert
    let record = &written[0];
    assert_eq!(record.version(), 3);
    assert_eq!(record.policy_hash(), Some(version.to_string().as_str()));
    assert_eq!(record.phase(), Some("pdr"));
    let line = serde_json::to_string(record).expect("serializes");
    assert!(line.contains("\"reviewer\":\"sato\""), "{line}");
    assert!(!line.contains("approver"), "{line}");
}

#[test]
fn a_record_on_a_node_without_a_policy_names_no_version_and_no_phase() {
    // Arrange
    let project = format_3(None);

    // Act
    let written = on_node(
        &project,
        "sato",
        None,
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
        },
        1,
    )
    .expect("recorded");

    // Assert
    assert_eq!(written[0].policy_hash(), None);
    assert_eq!(written[0].phase(), None);
}

#[test]
fn a_record_on_a_part_carries_the_hash_of_the_part_and_the_version_it_replaces() {
    // Arrange
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy.expect("a policy");
    let replaced: inka_core::hash::ViewHash =
        "sha256:626a0dacfaf157471fa9c64306e7eb94068ef9f185c46568addd917bd888d2c8"
            .parse()
            .expect("a hash");

    // Act
    let first = on_part(&project, "sato", None, accept_part("phases"), None, 1)
        .expect("an accept of a first version");
    let next = on_part(
        &project,
        "iwata",
        None,
        accept_part("current"),
        Some(replaced),
        2,
    )
    .expect("an accept that replaces a version");

    // Assert
    let hash_of = |name: &str| {
        policy
            .parts
            .iter()
            .find(|part| part.name == name)
            .expect("the part")
            .hash
    };
    assert_eq!(first.view_hash(), hash_of("phases"));
    assert_eq!(first.policy_hash(), None);
    assert_eq!(next.view_hash(), hash_of("current"));
    assert_eq!(next.policy_hash(), Some(replaced.to_string().as_str()));
    let line = serde_json::to_string(&next).expect("serializes");
    assert!(
        line.contains("\"target\":\"policy:current\",")
            && line.contains("\"side\":null,")
            && line.contains("\"ancestors\":[],\"tags\":[],"),
        "{line}"
    );
}

#[test]
fn writing_on_a_part_stores_the_version_whose_hash_recomputed_from_the_text_is_its_name() {
    // Arrange
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy.expect("a policy");

    // Act: two records under one version, then one under the next.
    on_part(&project, "sato", None, accept_part("list"), None, 1).expect("recorded");
    on_part(&project, "iwata", None, accept_part("list"), None, 2).expect("recorded");
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        POLICY.replace("current pdr", "current cdr"),
    )
    .expect("the policy writes");
    let next = argument(&project).policy.expect("a policy");
    on_part(
        &project,
        "sato",
        None,
        accept_part("current"),
        Some(policy.version),
        3,
    )
    .expect("recorded");

    // Assert: one file per version, holding its canonical text, named by the
    // hash of that text.
    let dir = project.store().join(POLICIES_DIR);
    let mut stored: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("the versions are stored")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    stored.sort();
    assert_eq!(stored.len(), 2, "{stored:?}");
    for path in &stored {
        let text = fs::read_to_string(path).expect("the version reads");
        let hash = version_hash(&text).to_string();
        let hex = hash.strip_prefix("sha256:").expect("a digest");
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some(format!("{hex}.inkapolicy").as_str())
        );
    }
    for version in [&policy, &next] {
        let read = records::load_version_with(
            &project.store(),
            version.version,
            &WorkingTree::new(project.dir.path()),
        )
        .expect("the store reads")
        .expect("the version is stored");
        assert_eq!(read, version.text);
    }
    let checked = records::check(project.dir.path(), Format::V3);
    assert_eq!(checked.errors.len(), 0, "{:?}", checked.errors);
}

#[test]
fn a_stored_version_that_is_not_its_name_stops_the_write_and_check_reports_it() {
    // Arrange: the file under the name of the version holds another text.
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy.expect("a policy");
    let hex = policy.version.to_string()["sha256:".len()..].to_owned();
    let dir = project.store().join(POLICIES_DIR);
    fs::create_dir_all(&dir).expect("the directory");
    let path = dir.join(format!("{hex}.inkapolicy"));
    fs::write(&path, "role chief { mallory }\n").expect("the file writes");

    // Act
    let refused = on_part(&project, "sato", None, accept_part("list"), None, 1);
    let checked = records::check(project.dir.path(), Format::V3);

    // Assert
    assert!(
        matches!(
            refused,
            Err(DecideError::Store(StoreError::BrokenVersion { .. }))
        ),
        "{refused:?}"
    );
    assert!(!project.store().join("sato.jsonl").exists());
    assert_eq!(
        fs::read_to_string(&path).expect("left as it was"),
        "role chief { mallory }\n"
    );
    assert_eq!(checked.errors.len(), 1, "{:?}", checked.errors);
    assert!(
        checked.errors[0]
            .message
            .contains("does not match its name"),
        "{}",
        checked.errors[0].message
    );
}

#[test]
fn a_record_v2_in_a_project_of_format_3_is_an_error_that_names_the_version() {
    // Arrange: a well-formed record v2 in the store of a project of format 3.
    let project = format_3(Some(POLICY));
    let record = Record::new(RecordFields {
        target: "fiat:leaf".parse().expect("a target"),
        view_hash: "sha256:3533bbaed5495ec44f18b38f5feac91e6705f359bab42d0fd5b585f5f015523e"
            .parse()
            .expect("a hash"),
        side: inka_core::graph::Side::Pro,
        label: Label::Accept,
        comment: None,
        re: None,
        ancestors: Vec::new(),
        tags: Vec::new(),
        approver: "sato".to_owned(),
        timestamp: instant(1),
        phase: "pdr".to_owned(),
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a record v2");
    let store = project.store();
    fs::create_dir_all(&store).expect("the store");
    fs::write(
        store.join("sato.jsonl"),
        format!("{}\n", serde_json::to_string(&record).expect("serializes")),
    )
    .expect("the line writes");

    // Act
    let error = records::load(&store, Format::V3, Issuers::shipped())
        .expect_err("format 3 reads no record v2");

    // Assert
    let StoreError::MalformedLine { line, message, .. } = &error else {
        panic!("a malformed line: {error}");
    };
    assert_eq!(*line, 1);
    assert!(
        message.contains("record version 2 is not read in a project of format 3"),
        "{message}"
    );
    // Recording refuses too: the store does not load.
    let refused = on_node(
        &project,
        "iwata",
        None,
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
        },
        2,
    );
    assert!(
        matches!(
            refused,
            Err(DecideError::Store(StoreError::MalformedLine { .. }))
        ),
        "{refused:?}"
    );
}

#[test]
fn a_record_v3_in_a_project_of_format_2_is_an_error_that_names_the_version() {
    // Arrange
    let line = vectors()
        .into_iter()
        .find(|(path, _)| path.ends_with("node-accept-minimal.toml"))
        .expect("the vector")
        .1
        .line;

    // Act
    let error = Record::from_line(&line).expect_err("format 2 reads records v2 only");

    // Assert
    assert!(
        error
            .to_string()
            .contains("record version 3 is not supported"),
        "{error}"
    );
}

#[test]
fn a_part_takes_an_accept_a_hold_an_abstain_and_a_release_and_says_nothing_of_a_node() {
    // Arrange
    let fields = |label: Label| PartFields {
        part: Part::Phases,
        view_hash: "sha256:adabb7fe0fafb8de79f87f76daa1b2e600dfb6a875308a1a83d35f1ea5bc9fda"
            .parse()
            .expect("a hash"),
        label,
        comment: Some("why".to_owned()),
        re: None,
        reviewer: "erin".to_owned(),
        timestamp: instant(1),
        phase: None,
        until: None,
        policy_hash: None,
        frontend: Frontend::Serve,
        signature: None,
    };

    // Act & Assert: the labels of a node's side are not a part's.
    for label in [Label::Resolved, Label::Dismiss] {
        assert_eq!(
            PartRecord::new(fields(label)),
            Err(RecordError::LabelOnAPart { label })
        );
    }
    for label in [Label::Accept, Label::Hold, Label::Abstain] {
        assert!(PartRecord::new(fields(label)).is_ok(), "{label:?}");
    }
    assert_eq!(
        PartRecord::new(fields(Label::Release)),
        Err(RecordError::ReleaseWithoutRe)
    );
    assert_eq!(
        PartRecord::new(PartFields {
            comment: None,
            ..fields(Label::Hold)
        }),
        Err(RecordError::MissingComment { label: Label::Hold })
    );
    // A line on a part that says where a node stands is refused.
    let line = serde_json::to_string(&PartRecord::new(fields(Label::Accept)).expect("a record"))
        .expect("serializes");
    for (from, to, field) in [
        ("\"side\":null", "\"side\":\"pro\"", "side"),
        (
            "\"ancestors\":[]",
            "\"ancestors\":[[\"a\",\"b\"]]",
            "ancestors",
        ),
        ("\"tags\":[]", "\"tags\":[\"eps\"]", "tags"),
    ] {
        let error = Recorded::from_line(&line.replace(from, to)).expect_err("refused");
        assert!(
            error.to_string().contains(&format!("has `{field}` empty")),
            "{error}"
        );
    }
    // And a part that is not one.
    let error =
        Recorded::from_line(&line.replace("policy:phases", "policy:stages")).expect_err("refused");
    assert!(
        error.to_string().contains("a part of the policy"),
        "{error}"
    );
}

#[test]
fn a_part_the_policy_does_not_have_and_a_project_without_a_policy_are_refused() {
    // Arrange
    let with_policy = format_3(Some(POLICY));
    let without = format_3(None);

    // Act
    let unknown = on_part(
        &with_policy,
        "sato",
        None,
        accept_part("role:nobody"),
        None,
        1,
    );
    let no_policy = on_part(&without, "sato", None, accept_part("list"), None, 1);

    // Assert
    assert!(
        matches!(&unknown, Err(DecideError::UnknownPart { part }) if part == "role:nobody"),
        "{unknown:?}"
    );
    assert!(
        matches!(no_policy, Err(DecideError::NoPolicy)),
        "{no_policy:?}"
    );
    assert!(!with_policy.store().join("sato.jsonl").exists());
    assert!(!with_policy.store().join(POLICIES_DIR).exists());
}

#[test]
fn a_hold_on_a_part_says_why_and_ends_by_its_release() {
    // Arrange
    let project = format_3(Some(POLICY));
    let unexplained = on_part(
        &project,
        "sato",
        None,
        PartOperation::Hold {
            part: "phases".to_owned(),
            comment: None,
        },
        None,
        1,
    );
    let hold = on_part(
        &project,
        "sato",
        None,
        PartOperation::Hold {
            part: "phases".to_owned(),
            comment: Some("cdr comes too early".to_owned()),
        },
        None,
        2,
    )
    .expect("a hold with a reason");

    // Act
    let release = on_part(
        &project,
        "iwata",
        None,
        PartOperation::Release {
            hold: hold.id(),
            comment: Some("agreed in the review".to_owned()),
        },
        None,
        3,
    )
    .expect("the release");
    let again = on_part(
        &project,
        "iwata",
        None,
        PartOperation::Release {
            hold: hold.id(),
            comment: Some("again".to_owned()),
        },
        None,
        4,
    );

    // Assert
    assert!(
        matches!(unexplained, Err(DecideError::Refused(_))),
        "{unexplained:?}"
    );
    assert_eq!(release.re(), Some(hold.id()));
    assert_eq!(release.part(), hold.part());
    assert_eq!(release.view_hash(), hold.view_hash());
    assert!(matches!(again, Err(DecideError::Refused(_))), "{again:?}");
}

#[test]
fn the_records_on_parts_count_for_no_node() {
    // Arrange: every part accepted, and nothing on the nodes.
    let project = format_3(Some(POLICY));
    let parts: Vec<String> = argument(&project)
        .policy
        .expect("a policy")
        .parts
        .iter()
        .map(|part| part.name.clone())
        .collect();
    for (second, part) in (1..).zip(&parts) {
        on_part(&project, "sato", None, accept_part(part), None, second).expect("recorded");
    }

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(project.records().len(), 0);
    assert!(evaluation.nodes.iter().all(|node| !node.established));
}

/// One frozen vector.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vector {
    line: String,
    canonical: String,
    id: String,
}

fn vectors() -> Vec<(PathBuf, Vector)> {
    let dir = golden_dir().join("record/v3");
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

fn canonical_of(record: &Recorded) -> Vec<u8> {
    match record {
        Recorded::Node(record) => record.canonical_bytes(),
        Recorded::Part(record) => record.canonical_bytes(),
    }
}

#[test]
fn every_recorded_vector_still_reads_writes_and_reduces_to_its_recorded_values() {
    let vectors = vectors();
    assert!(
        !vectors.is_empty(),
        "the v3 layout should be frozen by vectors"
    );

    for (path, vector) in &vectors {
        let name = path.display();

        // Act
        let record = Recorded::from_line(&vector.line)
            .unwrap_or_else(|error| panic!("{name}: the line should read: {error}"));

        // Assert
        assert_eq!(
            serde_json::to_string(&record).expect("serializes"),
            vector.line,
            "{name}: a record is written back as it was stored"
        );
        assert_eq!(
            String::from_utf8(canonical_of(&record)).expect("UTF-8"),
            vector.canonical,
            "{name}: the canonical bytes are frozen"
        );
        assert_eq!(record.id().to_string(), vector.id, "{name}: the identifier");
    }
}

#[test]
fn the_vector_set_covers_nodes_every_kind_of_part_signatures_and_references_to_holds() {
    // Arrange & Act
    let records: Vec<Recorded> = vectors()
        .iter()
        .map(|(_, vector)| Recorded::from_line(&vector.line).expect("the line reads"))
        .collect();

    // Assert
    let parts: Vec<&Part> = records
        .iter()
        .filter_map(|record| match record {
            Recorded::Part(record) => Some(record.part()),
            Recorded::Node(_) => None,
        })
        .collect();
    assert!(parts.iter().any(|part| matches!(part, Part::Role(_))));
    assert!(parts.iter().any(|part| matches!(part, Part::Rule(_))));
    for part in [Part::Phases, Part::Current, Part::List] {
        assert!(parts.contains(&&part), "{part}");
    }
    assert!(
        records
            .iter()
            .any(|record| matches!(record, Recorded::Node(_)))
    );
    assert!(records.iter().any(|record| record.signature().is_some()));
    assert!(records.iter().any(|record| record.signature().is_none()));
    for label in [Label::Accept, Label::Hold, Label::Abstain, Label::Release] {
        assert!(
            records
                .iter()
                .any(|record| record.label() == label && matches!(record, Recorded::Part(_))),
            "{label:?}"
        );
    }
    // Each `re` names a recorded hold by its identifier.
    let holds: Vec<_> = records
        .iter()
        .filter(|record| record.label() == Label::Hold)
        .map(Recorded::id)
        .collect();
    let referring: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            Recorded::Node(record) => record.re(),
            Recorded::Part(record) => record.re(),
        })
        .collect();
    assert_eq!(referring.len(), 2);
    for re in referring {
        assert!(holds.contains(&re));
    }
}

#[test]
fn a_signed_vector_holds_placeholders_and_fails_to_load() {
    // Arrange: the signed vectors keep placeholders for `sig` and `cert`.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let store = dir.path().join(RECORDS_DIR);
    fs::create_dir_all(&store).expect("the store");
    let line = vectors()
        .into_iter()
        .find(|(path, _)| path.ends_with("part-accept-list-signed.toml"))
        .expect("the vector")
        .1
        .line;
    fs::write(store.join("iwata.jsonl"), format!("{line}\n")).expect("the line writes");

    // Act
    let error = records::load(&store, Format::V3, Issuers::shipped()).expect_err("unverified");

    // Assert
    assert!(
        matches!(error, StoreError::Unverified { line: 1, .. }),
        "{error}"
    );
}

#[test]
fn a_signed_record_on_a_part_is_one_the_device_signs_and_the_store_verifies() {
    // Arrange
    let record: PartRecord = test_issuer::signed(
        PartFields {
            part: Part::Rule("accept fiat *".to_owned()),
            view_hash: "sha256:adabb7fe0fafb8de79f87f76daa1b2e600dfb6a875308a1a83d35f1ea5bc9fda"
                .parse()
                .expect("a hash"),
            label: Label::Accept,
            comment: None,
            re: None,
            reviewer: "iwata".to_owned(),
            timestamp: instant(1),
            phase: Some("pdr".to_owned()),
            until: None,
            policy_hash: None,
            frontend: Frontend::Browser,
            signature: None,
        },
        "1001",
        4,
    );
    let dir = tempfile::tempdir().expect("a temporary directory");
    let store = dir.path().join(RECORDS_DIR);
    fs::create_dir_all(&store).expect("the store");
    let line = serde_json::to_string(&record).expect("serializes");
    fs::write(store.join("iwata.jsonl"), format!("{line}\n")).expect("the line writes");

    // Act
    let read = records::load(&store, Format::V3, &test_issuer::issuers()).expect("it verifies");
    let tampered = line.replace("accept fiat *", "accept *");
    fs::write(store.join("iwata.jsonl"), format!("{tampered}\n")).expect("the line writes");
    let refused = records::load(&store, Format::V3, &test_issuer::issuers());

    // Assert
    assert_eq!(read.on_parts(), std::slice::from_ref(&record));
    assert_eq!(
        read.on_parts()[0].signer().map(Signer::reviewer),
        Some("iwata")
    );
    assert!(
        matches!(refused, Err(StoreError::Unverified { .. })),
        "{refused:?}"
    );
}

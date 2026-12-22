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
use inka_core::recording::{self, Operation, PartOperation, Refusal, Replaced};
use inka_core::records::{self, POLICIES_DIR, RECORDS_DIR, Records, StoreError};
use inka_core::review::{DecideError, Reviewer};
use inka_core::storage::{Entry, FileWrite, Read, ReadText, Storage, WorkingTree, WriteError};
use serde::Deserialize;

mod common;
use common::format3::{Project, fiat};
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
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n[evidence]\n\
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
        policy_canonical: argument.policy_canonical.as_ref(),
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
/// `device` when given, as a record that replaces the version the records
/// say is replaced.
fn on_part(
    project: &Project,
    approver: &str,
    device: Option<&Device>,
    operation: PartOperation,
    second: u32,
) -> Result<PartRecord, DecideError> {
    let storage = WorkingTree::new(project.dir.path());
    on_part_through(project, &storage, approver, device, operation, second)
}

/// Makes the version of the policy in the file formal as a first version:
/// `founder` accepts each of its parts, under no policy.
fn found(project: &Project, founder: &str) -> Vec<PartRecord> {
    let policy = argument(project).policy_canonical.expect("a policy");
    policy
        .parts
        .iter()
        .zip(40..)
        .map(|(part, second)| {
            on_part(project, founder, None, accept_part(&part.name), second)
                .expect("the part is accepted")
        })
        .collect()
}

/// As [`on_part`], with the records read and written through `storage`.
fn on_part_through<S: Storage>(
    project: &Project,
    storage: &S,
    approver: &str,
    device: Option<&Device>,
    operation: PartOperation,
    second: u32,
) -> Result<PartRecord, DecideError> {
    on_part_replacing(
        project,
        storage,
        approver,
        device,
        operation,
        Replaced::None,
        second,
    )
}

/// As [`on_part_through`], the record naming the version `replaced`
/// states, where [`on_part`] states none: a first version, or a version
/// that is formal already, whose records name it itself.
fn on_part_replacing<S: Storage>(
    project: &Project,
    storage: &S,
    approver: &str,
    device: Option<&Device>,
    operation: PartOperation,
    replaced: Replaced,
    second: u32,
) -> Result<PartRecord, DecideError> {
    let argument = argument(project);
    let store = project.store();
    let reviewer = Reviewer {
        storage,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Browser,
        issuers: Issuers::shipped(),
        device,
    };
    recording::apply_on_part(&reviewer, operation, replaced, instant(second))
}

/// As [`on_part`], unsigned, the record naming `replaced`, a formal version
/// the reviewer states the policy in the file replaces.
fn on_part_stating(
    project: &Project,
    approver: &str,
    replaced: inka_core::hash::ViewHash,
    operation: PartOperation,
    second: u32,
) -> Result<PartRecord, DecideError> {
    let storage = WorkingTree::new(project.dir.path());
    let replaced = Replaced::Version(replaced);
    on_part_replacing(
        project, &storage, approver, None, operation, replaced, second,
    )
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
    let policy = argument(&project)
        .policy_canonical
        .expect("the project has a policy");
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
            on_part(&project, "sato", None, accept_part(part), index)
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
        ..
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
    let version = argument(&project)
        .policy_canonical
        .expect("a policy")
        .version;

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
    let policy = argument(&project).policy_canonical.expect("a policy");

    // Act: an accept of a first version, which replaces none; then, that
    // version being formal and the policy moved on, one of the next.
    let first = on_part(&project, "sato", None, accept_part("phases"), 1)
        .expect("an accept of a first version");
    found(&project, "founder");
    move_on_to_cdr(&project);
    let replaced = policy.version;
    let policy = argument(&project).policy_canonical.expect("a policy");
    let next = on_part_stating(&project, "iwata", replaced, accept_part("current"), 2)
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
    let policy = argument(&project).policy_canonical.expect("a policy");

    // Act: two records under one version, then one under the next.
    on_part(&project, "sato", None, accept_part("list"), 1).expect("recorded");
    on_part(&project, "iwata", None, accept_part("list"), 2).expect("recorded");
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        POLICY.replace("current pdr", "current cdr"),
    )
    .expect("the policy writes");
    let next = argument(&project).policy_canonical.expect("a policy");
    on_part(&project, "sato", None, accept_part("current"), 3).expect("recorded");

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
    let policy = argument(&project).policy_canonical.expect("a policy");
    let hex = policy.version.to_string()["sha256:".len()..].to_owned();
    let dir = project.store().join(POLICIES_DIR);
    fs::create_dir_all(&dir).expect("the directory");
    let path = dir.join(format!("{hex}.inkapolicy"));
    fs::write(&path, "role chief { mallory }\n").expect("the file writes");

    // Act
    let refused = on_part(&project, "sato", None, accept_part("list"), 1);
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
fn a_stored_version_that_is_not_text_stops_the_load_and_the_error_names_the_file() {
    // Arrange: a file among the stored versions holds a byte that is not
    // UTF-8, under the name of a version.
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy_canonical.expect("a policy");
    let hex = policy.version.to_string()["sha256:".len()..].to_owned();
    let dir = project.store().join(POLICIES_DIR);
    fs::create_dir_all(&dir).expect("the directory");
    let path = dir.join(format!("{hex}.inkapolicy"));
    fs::write(&path, b"role chief { carol }\n\xff").expect("the file writes");

    // Act
    let loaded = records::load(&project.store(), Format::V3, Issuers::shipped());

    // Assert
    let Err(StoreError::BrokenVersion {
        path: named,
        message,
    }) = loaded
    else {
        panic!("a broken version: {loaded:?}");
    };
    assert_eq!(named, path);
    assert!(message.starts_with("it is not text"), "{message}");
}

#[test]
fn a_record_v2_in_the_store_is_an_error_that_says_how_to_move() {
    // Arrange: a well-formed record v2 in the store of a project.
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
    assert_eq!(message, inka_core::manifest::RECORD_V2_MOVED);
    for words in [
        "format 3 reads no record v2",
        "remove the old records",
        "review the argument again with `inka review`",
        "https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/",
    ] {
        assert!(message.contains(words), "{message}");
    }
    assert!(error.to_string().contains("sato.jsonl"), "{error}");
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
    let unknown = on_part(&with_policy, "sato", None, accept_part("role:nobody"), 1);
    let no_policy = on_part(&without, "sato", None, accept_part("list"), 1);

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
        .policy_canonical
        .expect("a policy")
        .parts
        .iter()
        .map(|part| part.name.clone())
        .collect();
    for (second, part) in (1..).zip(&parts) {
        on_part(&project, "sato", None, accept_part(part), second).expect("recorded");
    }

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(project.records().len(), 0);
    assert!(evaluation.nodes.iter().all(|node| !node.established));
}

/// The policy in the file of `project`, with `current` moved on to `cdr`:
/// another version, in which only the part `current` reads otherwise.
fn move_on_to_cdr(project: &Project) {
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        POLICY.replace("current pdr", "current cdr"),
    )
    .expect("the policy writes");
}

/// The stored version `version` names in the store of `project`, if it is
/// stored.
fn stored_version(project: &Project, version: inka_core::hash::ViewHash) -> Option<String> {
    records::load_version_with(
        &project.store(),
        version,
        &WorkingTree::new(project.dir.path()),
    )
    .expect("the store reads")
}

#[test]
fn a_hold_and_an_abstain_on_a_part_store_the_version_in_the_file_as_an_accept_does() {
    for operation in [
        PartOperation::Hold {
            part: "phases".to_owned(),
            comment: Some("cdr comes too early".to_owned()),
        },
        PartOperation::Abstain {
            part: "phases".to_owned(),
            comment: None,
        },
    ] {
        // Arrange
        let project = format_3(Some(POLICY));
        let policy = argument(&project).policy_canonical.expect("a policy");

        // Act
        on_part(&project, "sato", None, operation.clone(), 1).expect("recorded");

        // Assert
        assert_eq!(
            stored_version(&project, policy.version).as_deref(),
            Some(policy.text.as_str()),
            "{operation:?}"
        );
    }
}

#[test]
fn a_release_of_a_hold_on_a_part_names_the_version_of_when_it_is_written() {
    // Arrange: a hold on `current` under a first version, which is formal
    // and which the hold therefore names; then the policy moved on to a
    // second version, which changes that part and becomes formal.
    let project = format_3(Some(POLICY));
    let first = argument(&project).policy_canonical.expect("a policy");
    let founding = found(&project, "founder");
    let hold = on_part(
        &project,
        "sato",
        None,
        PartOperation::Hold {
            part: "current".to_owned(),
            comment: Some("cdr comes too early".to_owned()),
        },
        1,
    )
    .expect("the hold");
    move_on_to_cdr(&project);
    let second = argument(&project).policy_canonical.expect("a policy");
    assert_eq!(stored_version(&project, second.version), None);
    let accept = on_part_stating(&project, "sato", first.version, accept_part("current"), 2)
        .expect("the accept of the changed part");

    // Act: the release is written while the second version is the formal
    // one in the file.
    let release = on_part(
        &project,
        "iwata",
        None,
        PartOperation::Release {
            hold: hold.id(),
            comment: Some("agreed in the review".to_owned()),
        },
        3,
    )
    .expect("the release");

    // Assert: each names the version of when it was written — the hold
    // the first, formal then; the accept the first, which the second was
    // replacing; the release the second, formal by then — and the version
    // in the file when a record was written is stored.
    let named = |version: &inka_core::policy::canonical::Canonical| version.version.to_string();
    assert_eq!(hold.policy_hash(), Some(named(&first).as_str()));
    assert_eq!(accept.policy_hash(), Some(named(&first).as_str()));
    assert_eq!(release.policy_hash(), Some(named(&second).as_str()));
    assert_eq!(
        stored_version(&project, second.version).as_deref(),
        Some(second.text.as_str())
    );
    assert_eq!(
        stored_version(&project, first.version).as_deref(),
        Some(first.text.as_str())
    );
    let read = load(&project);
    let (of_the_founder, others): (Vec<_>, Vec<_>) = read
        .on_parts()
        .iter()
        .cloned()
        .partition(|record| record.reviewer() == "founder");
    assert_eq!(of_the_founder, founding);
    assert_eq!(others, [release, hold, accept]);
}

#[test]
fn an_abstain_of_a_hold_on_a_part_names_the_hold_and_leaves_it_to_be_released() {
    // Arrange: a hold under a first version, and the policy moved on.
    let project = format_3(Some(POLICY));
    let first = argument(&project).policy_canonical.expect("a policy");
    found(&project, "founder");
    let hold = on_part(
        &project,
        "sato",
        None,
        PartOperation::Hold {
            part: "current".to_owned(),
            comment: Some("pdr is not passed".to_owned()),
        },
        1,
    )
    .expect("the hold");
    move_on_to_cdr(&project);
    let second = argument(&project).policy_canonical.expect("a policy");
    let unknown = hold.view_hash().to_string().parse().expect("an identifier");

    // Act: each record states the first version, which the version in
    // the file, not formal yet, replaces.
    let abstain = on_part_stating(
        &project,
        "iwata",
        first.version,
        PartOperation::AbstainOnHold {
            hold: hold.id(),
            comment: None,
        },
        2,
    )
    .expect("the abstain of the hold");
    let of_no_hold = on_part_stating(
        &project,
        "iwata",
        first.version,
        PartOperation::AbstainOnHold {
            hold: unknown,
            comment: None,
        },
        3,
    );
    let release = on_part_stating(
        &project,
        "sato",
        first.version,
        PartOperation::Release {
            hold: hold.id(),
            comment: Some("passed since".to_owned()),
        },
        4,
    )
    .expect("the hold is still there to release");
    let of_a_released_hold = on_part_stating(
        &project,
        "erin",
        first.version,
        PartOperation::AbstainOnHold {
            hold: hold.id(),
            comment: None,
        },
        5,
    );

    // Assert: the abstain is about the hold: its `re`, its part and its
    // view hash, which is not that of the part as the file has it now.
    assert_eq!(abstain.label(), Label::Abstain);
    assert_eq!(abstain.re(), Some(hold.id()));
    assert_eq!(abstain.part(), hold.part());
    assert_eq!(abstain.view_hash(), hold.view_hash());
    let now = second
        .parts
        .iter()
        .find(|part| part.name == "current")
        .expect("the part");
    assert_ne!(abstain.view_hash(), now.hash);
    assert_eq!(
        abstain.policy_hash(),
        Some(first.version.to_string().as_str())
    );
    assert!(
        matches!(
            &of_no_hold,
            Err(DecideError::Refused(Refusal::NoSuchHold { id })) if *id == unknown
        ),
        "{of_no_hold:?}"
    );
    assert_eq!(release.re(), Some(hold.id()));
    assert!(
        matches!(
            &of_a_released_hold,
            Err(DecideError::Refused(Refusal::AlreadyReleased { id })) if *id == hold.id()
        ),
        "{of_a_released_hold:?}"
    );
    let recorded: Vec<PartRecord> = load(&project)
        .on_parts()
        .iter()
        .filter(|record| record.reviewer() != "founder")
        .cloned()
        .collect();
    assert_eq!(recorded, [abstain, hold, release]);
}

#[test]
fn a_second_record_of_a_reviewer_on_a_part_as_it_reads_now_says_why() {
    // Arrange: an unsigned reviewer and a signed one, each with a first
    // accept of the list, which needs no comment — the second of the two
    // with the record of the first in the store.
    let project = format_3(Some(POLICY));
    let device = iwata();
    let reviewers = [("sato", None), ("iwata", Some(&device))];
    let repeat = |comment: Option<&str>| PartOperation::Accept {
        part: "list".to_owned(),
        comment: comment.map(str::to_owned),
    };
    for (second, (reviewer, device)) in (1..).zip(reviewers) {
        on_part(&project, reviewer, device, repeat(None), second)
            .expect("a first accept needs no comment");
    }

    for (second, (reviewer, device)) in (10..).step_by(10).zip(reviewers) {
        // Act
        let unexplained = on_part(&project, reviewer, device, repeat(None), second);
        let explained = on_part(
            &project,
            reviewer,
            device,
            repeat(Some("read again")),
            second + 1,
        );

        // Assert
        assert!(
            matches!(
                &unexplained,
                Err(DecideError::Refused(Refusal::CommentRequiredAgain { id, approver }))
                    if id == "policy:list" && approver == reviewer
            ),
            "{reviewer}: {unexplained:?}"
        );
        let explained = explained.expect("a further record that says why is recorded");
        assert_eq!(explained.comment(), Some("read again"), "{reviewer}");
    }
    // The refused records are not in the store: two of each reviewer.
    assert_eq!(load(&project).on_parts().len(), 4);
}

#[test]
fn a_part_that_reads_otherwise_now_is_not_one_the_reviewer_has_a_record_on() {
    // Arrange: an accept of `current`, and then the policy moved on.
    let project = format_3(Some(POLICY));
    let first = argument(&project).policy_canonical.expect("a policy");
    found(&project, "founder");
    on_part(&project, "sato", None, accept_part("current"), 1).expect("recorded");
    move_on_to_cdr(&project);

    // Act
    let next = on_part_stating(&project, "sato", first.version, accept_part("current"), 2);

    // Assert: it is recorded without a comment, and names the version it
    // replaces.
    let next = next.expect("the first record on the part as it reads now");
    assert_eq!(next.policy_hash(), Some(first.version.to_string().as_str()));
}

#[test]
fn a_version_that_does_not_hash_to_the_name_it_is_handed_over_under_is_not_stored() {
    // Arrange: a record on a part, and the text of the policy under the
    // hash of another text.
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy_canonical.expect("a policy");
    let other = version_hash("role chief { mallory }\n");
    let record = PartRecord::new(PartFields {
        part: Part::List,
        view_hash: policy.parts.last().expect("the list").hash,
        label: Label::Accept,
        comment: None,
        re: None,
        reviewer: "sato".to_owned(),
        timestamp: instant(1),
        phase: Some("pdr".to_owned()),
        until: None,
        policy_hash: None,
        frontend: Frontend::Browser,
        signature: None,
    })
    .expect("a record");

    // Act
    let refused = records::record_on_parts(
        &WorkingTree::new(project.dir.path()),
        &project.store(),
        (other, &policy.text),
        &[record],
    );

    // Assert: refused by the hash the text does have, with neither the
    // version nor the record written.
    let Err(StoreError::MismatchedVersion { path, message }) = &refused else {
        panic!("a mismatched version: {refused:?}");
    };
    let hex = other.to_string()["sha256:".len()..].to_owned();
    assert_eq!(
        path,
        &project
            .store()
            .join(POLICIES_DIR)
            .join(format!("{hex}.inkapolicy"))
    );
    assert_eq!(message, &format!("its text hashes to {}", policy.version));
    assert!(!project.store().join("sato.jsonl").exists());
    assert!(!project.store().join(POLICIES_DIR).exists());
}

/// A working tree in which the file at `unopened` fails the test when it is
/// opened: what a pipe nobody writes to would never return from.
struct NeverOpens<'s> {
    inner: &'s WorkingTree,
    unopened: PathBuf,
}

impl ReadText for NeverOpens<'_> {
    fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
        assert_ne!(path, self.unopened, "{} was opened", path.display());
        self.inner.read(path)
    }

    fn list(&self, dir: &std::path::Path) -> std::io::Result<Vec<Entry>> {
        self.inner.list(dir)
    }

    fn is_file(&self, path: &std::path::Path) -> bool {
        self.inner.is_file(path)
    }

    fn real_path(&self, path: &std::path::Path) -> std::io::Result<PathBuf> {
        self.inner.real_path(path)
    }
}

impl Storage for NeverOpens<'_> {
    type State = <WorkingTree as Storage>::State;

    fn state(&self) -> Self::State {
        self.inner.state()
    }

    fn take_in(&self, state: &mut Self::State, read: Read<'_>) {
        self.inner.take_in(state, read);
    }

    fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]) {
        self.inner.take_in_written(state, files);
    }

    fn write(&self, state: &Self::State, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.inner.write(state, files)
    }
}

#[test]
fn what_stands_under_the_name_of_a_version_and_is_no_regular_file_is_refused_and_not_opened() {
    // Arrange: a directory where the version of the policy would be stored.
    // It is no regular file, as a pipe is not, and one a test can make
    // anywhere.
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy_canonical.expect("a policy");
    let hex = policy.version.to_string()["sha256:".len()..].to_owned();
    let path = project
        .store()
        .join(POLICIES_DIR)
        .join(format!("{hex}.inkapolicy"));
    fs::create_dir_all(&path).expect("the directory");
    let inner = WorkingTree::new(project.dir.path());
    let storage = NeverOpens {
        inner: &inner,
        unopened: path.clone(),
    };

    // Act
    let written = on_part_through(&project, &storage, "sato", None, accept_part("list"), 1);
    let read = records::load_version_with(&project.store(), policy.version, &storage);

    // Assert: both say what is there, and nothing is recorded.
    for refused in [
        written.map(|_| ()).map_err(|error| error.to_string()),
        read.map(|_| ()).map_err(|error| error.to_string()),
    ] {
        let message = refused.expect_err("no regular file is no stored version");
        assert!(
            message.contains(&format!("failed to read {}", path.display()))
                && message.contains("not a regular file"),
            "{message}"
        );
    }
    assert!(!project.store().join("sato.jsonl").exists());
    assert!(path.is_dir());
}

#[test]
fn a_record_v3_on_a_node_deserializes_as_a_record_and_one_on_a_part_does_not() {
    // Arrange
    let line_of = |name: &str| {
        vectors()
            .into_iter()
            .find(|(path, _)| path.ends_with(name))
            .expect("the vector")
            .1
            .line
    };
    let on_a_node = line_of("node-accept-without-phases.toml");
    let on_a_part = line_of("part-accept-role.toml");

    // Act
    let node = serde_json::from_str::<Record>(&on_a_node);
    let part = serde_json::from_str::<Record>(&on_a_part);

    // Assert: the node is the record a store of format 3 reads from the
    // line, in the layout v3; the part is refused as a part.
    let node = node.expect("a record v3 on a node deserializes");
    assert_eq!(node.version(), 3);
    assert_eq!(node.phase(), None);
    assert_eq!(
        Recorded::from_line(&on_a_node).expect("the line reads"),
        Recorded::Node(node.clone())
    );
    assert_eq!(serde_json::to_string(&node).expect("serializes"), on_a_node);
    let error = part.expect_err("a record on a part is no record on a node");
    let Ok(Recorded::Part(record)) = Recorded::from_line(&on_a_part) else {
        panic!("the vector is a record on a part");
    };
    assert_eq!(
        error.to_string(),
        RecordError::OnAPart {
            target: record.target()
        }
        .to_string()
    );
}

#[test]
fn a_record_v3_on_a_node_without_its_side_is_refused() {
    // Arrange: a record on a node with `side` null, and with no `side`.
    let line = vectors()
        .into_iter()
        .find(|(path, _)| path.ends_with("node-accept-minimal.toml"))
        .expect("the vector")
        .1
        .line;
    let null = line.replace("\"side\":\"pro\"", "\"side\":null");
    let absent = line.replace("\"side\":\"pro\",", "");
    assert!(null != line && absent != line);

    for line in [null, absent] {
        // Act
        let read = Recorded::from_line(&line);
        let deserialized = serde_json::from_str::<Record>(&line);

        // Assert
        assert!(
            matches!(
                read,
                Err(inka_core::record::v2::ReadError::Record(
                    RecordError::NoSide
                ))
            ),
            "{read:?}"
        );
        let error = deserialized.expect_err("a record on a node states its side");
        assert_eq!(error.to_string(), RecordError::NoSide.to_string());
    }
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

/// A device that holds the certificate of `iwata` alone: the key that would
/// sign is kept elsewhere.
fn iwata_s_certificate_alone() -> Device {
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
    Device::certified(certificate, Issuers::shipped(), 0).expect("the certificate holds")
}

#[test]
fn a_part_is_not_recorded_on_under_a_certificate_alone_and_the_store_still_loads() {
    // Arrange: a device with the certificate and without its key. What it
    // builds is a draft, which nothing signs for a record on a part.
    let project = format_3(Some(POLICY));
    let certified = iwata_s_certificate_alone();

    // Act
    let refused = on_part(&project, "iwata", Some(&certified), accept_part("list"), 1);

    // Assert: refused in words that say who writes such a record, with
    // neither the record nor the version written, and the store loads.
    let refused = refused.expect_err("a certificate alone signs no record on a part");
    assert!(
        matches!(refused, DecideError::PartUnderCertificateAlone),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        "a record on a part of the policy is written signed with the key on this device, or \
         unsigned: this device holds a certificate alone, and a record on a part is not signed \
         where its key is kept; nothing was written"
    );
    assert!(!project.store().join("iwata.jsonl").exists());
    assert!(!project.store().join(POLICIES_DIR).exists());
    assert!(
        records::load(&project.store(), Format::V3, Issuers::shipped()).is_ok(),
        "the store loads"
    );

    // And a device that signs, and a reviewer without one, still record.
    let device = iwata();
    let signed = on_part(&project, "iwata", Some(&device), accept_part("list"), 2)
        .expect("a device with its key records");
    let unsigned =
        on_part(&project, "sato", None, accept_part("list"), 3).expect("unsigned records");
    assert!(signed.signature().is_some());
    assert!(unsigned.signature().is_none());
    assert_eq!(load(&project).on_parts(), [signed, unsigned]);
}

/// [`POLICY`] with a second rule under the heading of its last: both load,
/// and canonicalize to two parts of one name with two hashes.
const POLICY_WITH_ONE_HEADING_TWICE: &str = "role chief { iwata, sato }\n\nphases { pdr, cdr }\ncurrent pdr\n\n\
     accept policy {\n    require: role(chief)\n}\n\n\
     accept fiat * {\n    require: any(1)\n}\n\n\
     accept fiat * {\n    require: any(2)\n}\n";

#[test]
fn a_part_whose_name_two_parts_of_the_policy_have_takes_no_accept_hold_or_abstain() {
    // Arrange: a hold on the rule while the policy has one rule under its
    // heading, and then a second rule under the same heading.
    let project = format_3(Some(POLICY));
    let name = "rule:accept fiat *";
    let hold = on_part(
        &project,
        "sato",
        None,
        PartOperation::Hold {
            part: name.to_owned(),
            comment: Some("one is too few".to_owned()),
        },
        1,
    )
    .expect("a hold while the name is of one part");
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        POLICY_WITH_ONE_HEADING_TWICE,
    )
    .expect("the policy writes");
    let policy = argument(&project).policy_canonical.expect("it loads");
    let hashes: Vec<_> = policy
        .parts
        .iter()
        .filter(|part| part.name == name)
        .map(|part| part.hash)
        .collect();
    assert_eq!(hashes.len(), 2, "two parts of one name");
    assert_ne!(hashes[0], hashes[1], "with two hashes");
    let before = fs::read(project.store().join("sato.jsonl")).expect("the records");

    // Act
    let comment = || Some("which one".to_owned());
    let refusals = [
        PartOperation::Accept {
            part: name.to_owned(),
            comment: comment(),
        },
        PartOperation::Hold {
            part: name.to_owned(),
            comment: comment(),
        },
        PartOperation::Abstain {
            part: name.to_owned(),
            comment: comment(),
        },
    ]
    .map(|operation| on_part(&project, "iwata", None, operation, 2));

    // Assert: each is refused by the name, and nothing is written.
    for refused in refusals {
        let refused = refused.expect_err("the name is of two parts");
        assert!(
            matches!(&refused, DecideError::AmbiguousPart { part } if part == name),
            "{refused:?}"
        );
        assert_eq!(
            refused.to_string(),
            "the policy has more than one part `rule:accept fiat *`: a record names a part by \
             its name, and would not say which of them it is on; `inka check` reports the parts \
             that share a name, and the part is recorded on once the policy has one of that name"
        );
    }
    assert!(!project.store().join("iwata.jsonl").exists());
    assert_eq!(
        fs::read(project.store().join("sato.jsonl")).expect("the records"),
        before
    );
    assert!(stored_version(&project, policy.version).is_none());

    // And a release names its hold by the id of the record, and a part of
    // another name is recorded on as before.
    let release = on_part(
        &project,
        "iwata",
        None,
        PartOperation::Release {
            hold: hold.id(),
            comment: Some("two rules now".to_owned()),
        },
        3,
    )
    .expect("the hold is named by its id");
    assert_eq!(release.re(), Some(hold.id()));
    assert_eq!(release.view_hash(), hold.view_hash());
    on_part(&project, "iwata", None, accept_part("phases"), 4)
        .expect("a name of one part is recorded on");
}

/// The files of one write: each path with its content.
type Written = Vec<(PathBuf, Vec<u8>)>;

/// A working tree that keeps the paths and the content of every write made
/// through it, and runs `before_write` just before each.
struct Capturing<'s, F: Fn()> {
    inner: &'s WorkingTree,
    written: std::sync::Mutex<Vec<Written>>,
    before_write: F,
}

impl<F: Fn()> ReadText for Capturing<'_, F> {
    fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
        self.inner.read(path)
    }

    fn list(&self, dir: &std::path::Path) -> std::io::Result<Vec<Entry>> {
        self.inner.list(dir)
    }

    fn is_file(&self, path: &std::path::Path) -> bool {
        self.inner.is_file(path)
    }

    fn real_path(&self, path: &std::path::Path) -> std::io::Result<PathBuf> {
        self.inner.real_path(path)
    }
}

impl<F: Fn()> Storage for Capturing<'_, F> {
    type State = <WorkingTree as Storage>::State;

    fn state(&self) -> Self::State {
        self.inner.state()
    }

    fn take_in(&self, state: &mut Self::State, read: Read<'_>) {
        self.inner.take_in(state, read);
    }

    fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]) {
        self.inner.take_in_written(state, files);
    }

    fn write(&self, state: &Self::State, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.written.lock().expect("no test panicked").push(
            files
                .iter()
                .map(|file| (file.path.to_owned(), file.content.to_owned()))
                .collect(),
        );
        (self.before_write)();
        self.inner.write(state, files)
    }
}

#[test]
fn a_record_on_a_part_and_its_version_are_written_in_one_conditional_write() {
    // Arrange
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy_canonical.expect("a policy");
    let hex = policy.version.to_string()["sha256:".len()..].to_owned();
    let version = project
        .store()
        .join(POLICIES_DIR)
        .join(format!("{hex}.inkapolicy"));
    let records = project.store().join("sato.jsonl");
    let inner = WorkingTree::new(project.dir.path());
    let storage = Capturing {
        inner: &inner,
        written: std::sync::Mutex::default(),
        before_write: || {},
    };

    // Act
    let record = on_part_through(&project, &storage, "sato", None, accept_part("list"), 1)
        .expect("recorded");

    // Assert: one write, of the version with its canonical text and of the
    // reviewer's file with the record.
    let written = storage.written.into_inner().expect("no test panicked");
    let line = format!("{}\n", serde_json::to_string(&record).expect("serializes"));
    assert_eq!(
        written,
        [vec![
            (version, policy.text.clone().into_bytes()),
            (records, line.into_bytes()),
        ]]
    );
}

#[test]
fn a_store_changed_before_the_write_gets_neither_the_record_nor_the_version() {
    // Arrange: a reviewer's file is there, and another record is appended to
    // it between the reading of the store and the write.
    let project = format_3(Some(POLICY));
    let argument = argument(&project);
    let policy = argument.policy_canonical.expect("a policy");
    on_node(
        &project,
        "iwata",
        None,
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
        },
        1,
    )
    .expect("a record on a node");
    let others = project.store().join("iwata.jsonl");
    let before = fs::read(&others).expect("the records");
    let mut after = before.clone();
    after.extend_from_slice(&before);
    let inner = WorkingTree::new(project.dir.path());
    let storage = Capturing {
        inner: &inner,
        written: std::sync::Mutex::default(),
        before_write: || fs::write(&others, &after).expect("the file writes"),
    };

    // Act
    let refused = on_part_through(&project, &storage, "sato", None, accept_part("list"), 2);

    // Assert: the one write is refused as a whole. Neither file is made,
    // and the file that changed is left as it changed.
    assert!(
        matches!(refused, Err(DecideError::Store(StoreError::Changed { .. }))),
        "{refused:?}"
    );
    let written = storage.written.into_inner().expect("no test panicked");
    assert_eq!(written.len(), 1, "one write was asked for: {written:?}");
    assert_eq!(written[0].len(), 2, "of both files: {written:?}");
    assert!(!project.store().join("sato.jsonl").exists());
    assert!(stored_version(&project, policy.version).is_none());
    assert!(!project.store().join(POLICIES_DIR).exists());
    assert_eq!(fs::read(&others).expect("the records"), after);
}

#[test]
fn the_same_record_made_again_stores_the_version_a_failed_write_left_it_without() {
    // Arrange: a record on a part whose version is gone, as a write that
    // failed after both files and could not put the record file back leaves
    // them.
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy_canonical.expect("a policy");
    let record = on_part(&project, "sato", None, accept_part("list"), 1).expect("recorded");
    let hex = policy.version.to_string()["sha256:".len()..].to_owned();
    let version = project
        .store()
        .join(POLICIES_DIR)
        .join(format!("{hex}.inkapolicy"));
    fs::remove_file(&version).expect("the version is removed");
    let records = fs::read(project.store().join("sato.jsonl")).expect("the records");

    // Act: the same operation, at the same instant.
    let again = on_part(&project, "sato", None, accept_part("list"), 1);

    // Assert: refused as the record that is there, which is not written a
    // second time, and the version is stored again.
    assert!(
        matches!(
            &again,
            Err(DecideError::Refused(Refusal::AlreadyRecorded { id, .. })) if *id == record.id()
        ),
        "{again:?}"
    );
    assert_eq!(
        fs::read(project.store().join("sato.jsonl")).expect("the records"),
        records
    );
    assert_eq!(
        stored_version(&project, policy.version).as_deref(),
        Some(policy.text.as_str())
    );
    let checked = records::check(project.dir.path(), Format::V3);
    assert_eq!(checked.errors.len(), 0, "{:?}", checked.errors);
}

/// Removes the stored `version` of `project`, as a write that failed after
/// both files and could not put the record file back leaves the store.
fn lose_version(project: &Project, version: inka_core::hash::ViewHash) {
    let hex = version.to_string()["sha256:".len()..].to_owned();
    let file = project
        .store()
        .join(POLICIES_DIR)
        .join(format!("{hex}.inkapolicy"));
    fs::remove_file(file).expect("the version is removed");
}

#[test]
fn the_same_release_made_again_stores_the_version_a_failed_write_left_it_without() {
    // Arrange: a hold and its release, whose version is gone. The release
    // is itself what makes the hold a released one.
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy_canonical.expect("a policy");
    let hold = on_part(
        &project,
        "sato",
        None,
        PartOperation::Hold {
            part: "phases".to_owned(),
            comment: Some("cdr comes too early".to_owned()),
        },
        1,
    )
    .expect("the hold");
    let release = || PartOperation::Release {
        hold: hold.id(),
        comment: Some("agreed in the review".to_owned()),
    };
    let released = on_part(&project, "iwata", None, release(), 2).expect("the release");
    lose_version(&project, policy.version);
    let records = fs::read(project.store().join("iwata.jsonl")).expect("the records");

    // Act: the same release at the same instant, and another one.
    let again = on_part(&project, "iwata", None, release(), 2);
    let another = on_part(&project, "iwata", None, release(), 3);

    // Assert: the first is refused as the record that is there, and stores
    // the version again; a new release of the hold is refused as before.
    assert!(
        matches!(
            &again,
            Err(DecideError::Refused(Refusal::AlreadyRecorded { id, .. })) if *id == released.id()
        ),
        "{again:?}"
    );
    assert!(
        matches!(
            &another,
            Err(DecideError::Refused(Refusal::AlreadyReleased { id })) if *id == hold.id()
        ),
        "{another:?}"
    );
    assert_eq!(
        fs::read(project.store().join("iwata.jsonl")).expect("the records"),
        records
    );
    assert_eq!(
        stored_version(&project, policy.version).as_deref(),
        Some(policy.text.as_str())
    );
    let checked = records::check(project.dir.path(), Format::V3);
    assert_eq!(checked.errors.len(), 0, "{:?}", checked.errors);
}

#[test]
fn the_same_abstain_of_a_hold_made_again_stores_the_version_though_the_hold_is_released_since() {
    // Arrange: an abstain of a hold, the release of that hold by another
    // reviewer after it, and the version gone.
    let project = format_3(Some(POLICY));
    let policy = argument(&project).policy_canonical.expect("a policy");
    let hold = on_part(
        &project,
        "sato",
        None,
        PartOperation::Hold {
            part: "phases".to_owned(),
            comment: Some("cdr comes too early".to_owned()),
        },
        1,
    )
    .expect("the hold");
    let abstain = || PartOperation::AbstainOnHold {
        hold: hold.id(),
        comment: None,
    };
    let abstained = on_part(&project, "iwata", None, abstain(), 2).expect("the abstain");
    on_part(
        &project,
        "sato",
        None,
        PartOperation::Release {
            hold: hold.id(),
            comment: Some("agreed in the review".to_owned()),
        },
        3,
    )
    .expect("the release");
    lose_version(&project, policy.version);
    let records = fs::read(project.store().join("iwata.jsonl")).expect("the records");

    // Act
    let again = on_part(&project, "iwata", None, abstain(), 2);

    // Assert
    assert!(
        matches!(
            &again,
            Err(DecideError::Refused(Refusal::AlreadyRecorded { id, .. })) if *id == abstained.id()
        ),
        "{again:?}"
    );
    assert_eq!(
        fs::read(project.store().join("iwata.jsonl")).expect("the records"),
        records
    );
    assert_eq!(
        stored_version(&project, policy.version).as_deref(),
        Some(policy.text.as_str())
    );
}

#[test]
fn a_stored_version_with_crlf_is_reported_as_line_endings_and_an_edited_one_as_edited() {
    // Arrange: two stored versions, as a checkout that converts line
    // endings leaves them; one of them was edited as well.
    let project = format_3(Some(POLICY));
    let first = argument(&project).policy_canonical.expect("a policy");
    on_part(&project, "sato", None, accept_part("list"), 1).expect("recorded");
    move_on_to_cdr(&project);
    let second = argument(&project).policy_canonical.expect("a policy");
    on_part(&project, "sato", None, accept_part("current"), 2).expect("recorded");
    let file = |version: inka_core::hash::ViewHash| {
        let hex = version.to_string()["sha256:".len()..].to_owned();
        project
            .store()
            .join(POLICIES_DIR)
            .join(format!("{hex}.inkapolicy"))
    };
    assert!(first.text.contains('\n') && !first.text.contains('\r'));
    fs::write(file(first.version), first.text.replace('\n', "\r\n")).expect("the file writes");
    fs::write(
        file(second.version),
        second
            .text
            .replace("iwata", "mallory")
            .replace('\n', "\r\n"),
    )
    .expect("the file writes");

    // Act
    let checked = records::check(project.dir.path(), Format::V3);

    // Assert: the converted one is said to be that, with what repairs it;
    // the edited one hashes to another value with LF too, and is said to
    // be edited.
    let mut messages: Vec<(PathBuf, String)> = checked
        .errors
        .iter()
        .map(|error| {
            let (path, message) = error
                .message
                .split_once(": ")
                .expect("a path and a message");
            (PathBuf::from(path), message.to_owned())
        })
        .collect();
    messages.sort();
    let mut expected = vec![
        (
            file(first.version),
            "the stored version of the policy has CRLF line endings, which git's line-ending \
             conversion writes, and matches its name with LF: nothing of it was edited; run \
             `inka fmt` to give it LF line endings again, and add `records/policies/** -text` \
             to `.gitattributes` in the project directory, so that git does not convert it again"
                .to_owned(),
        ),
        (
            file(second.version),
            format!(
                "the stored version of the policy does not match its name: its text hashes to \
                 {}; a stored version is never edited",
                version_hash(
                    &second
                        .text
                        .replace("iwata", "mallory")
                        .replace('\n', "\r\n")
                )
            ),
        ),
    ];
    expected.sort();
    assert_eq!(messages, expected);
}

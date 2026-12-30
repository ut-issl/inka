//! Bind evaluation against imported test evidence.
//!
//! Each test mirrors a row of the evaluation-example table in
//! `docs/en/design/test-evidence.md`: a bind is established only when a
//! valid acceptance and all-required-pass evidence exist together, acceptance
//! staleness and evidence failure are independent causes, and a reference
//! without imported evidence is the per-bind missing-evidence outcome.

use std::fs;
use std::path::PathBuf;

use inka_core::eval::{BlameReason, Evaluation, evaluate};
use inka_core::evidence::{self, EvidenceSet};
use inka_core::graph::Side;
use inka_core::hash::LocalView;
use inka_core::manifest::PhasesSection;
use inka_core::record::Target;
use inka_core::record::node::{Frontend, Label, NodeFields, Record};
use inka_core::records::Records;
use inka_core::view::{ArgumentView, Evidence, EvidenceKind, Mode, NodeComments, ViewNode};

/// The bind under test and its contract fixtures.
const BIND_ID: &str = "hash_claim";
const DESCRIPTION: &str = "the hash survives a round trip";
const TEST_ID: &str = "inka/tests/hash_props.rs::roundtrip";
const BODY_A: &str = "#[test]\nfn roundtrip() { assert!(true); }\n";
const BODY_B: &str = "#[test]\nfn roundtrip() { assert!(really(true)); }\n";

/// A scratch directory holding one evidence file, cleaned up on drop.
struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "inka-eval-evidence-test-{}-{name}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("the scratch directory should be creatable");
        Self { dir }
    }

    /// Loads an evidence set whose one test carries `body` and `executions`,
    /// written as raw JSON entries like `{"case": "default", "outcome": "pass"}`.
    fn evidence(&self, body: &str, executions: &[&str]) -> EvidenceSet {
        self.evidence_for(TEST_ID, body, executions)
    }

    fn evidence_for(&self, test_id: &str, body: &str, executions: &[&str]) -> EvidenceSet {
        let body_json = serde_json::to_string(body).expect("a JSON string");
        let entries = executions.join(", ");
        let contents = format!(
            r#"{{"v": 1, "tests": [{{"id": "{test_id}", "body": {body_json}, "executions": [{entries}]}}]}}"#
        );
        let path = self.dir.join("evidence.json");
        fs::write(&path, contents).expect("the evidence file should be writable");
        evidence::load_files(
            &self.dir,
            &[PathBuf::from("evidence.json")],
            &inka_core::storage::DiskText,
        )
        .expect("the fixture evidence should load")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A single-node argument: one bind referencing [`TEST_ID`].
fn bind_view() -> ArgumentView {
    let node = ViewNode {
        id: BIND_ID.to_owned(),
        mode: Mode::Bind,
        namespace: "test".to_owned(),
        file: String::new(),
        description: DESCRIPTION.to_owned(),
        tags: Vec::new(),
        evidence: Some(Evidence {
            kind: EvidenceKind::Test,
            target: TEST_ID.to_owned(),
        }),
        deadline: None,
        children: Vec::new(),
        defeaters: Vec::new(),
        side: Some(Side::Pro),
        comments: NodeComments::default(),
        references: Vec::new(),
    };
    ArgumentView {
        nodes: vec![node],
        edges: Vec::new(),
        roots: Vec::new(),
        declared_at: std::collections::BTreeMap::new(),
        items: Vec::new(),
    }
}

fn phases() -> PhasesSection {
    PhasesSection {
        order: vec!["M1".to_owned()],
        current: "M1".to_owned(),
    }
}

/// An acceptance bound to the interface of `body` + `cases`, the way a human
/// accepts the reviewed contract.
fn acceptance_for(body: &str, cases: &[&str]) -> Record {
    let interface = evidence::interface_hash(TEST_ID, body, cases);
    let view_hash = LocalView::bind(DESCRIPTION, None, interface).view_hash();
    Record::new(NodeFields {
        target: Target::new(Mode::Bind, BIND_ID).expect("a valid target"),
        view_hash,
        side: Side::Pro,
        label: Label::Accept,
        comment: None,
        re: None,
        ancestors: Vec::new(),
        tags: Vec::new(),
        reviewer: "iwata".to_owned(),
        timestamp: "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
        phase: Some("M1".to_owned()),
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record")
}

fn run(records: &[Record], evidence: &EvidenceSet) -> Evaluation {
    evaluate(
        &bind_view(),
        &phases(),
        None,
        &Records::on_nodes_of(records.to_vec()),
        evidence,
    )
    .expect("evaluation runs")
}

fn bind_reasons(evaluation: &Evaluation) -> Vec<BlameReason> {
    evaluation
        .blame
        .iter()
        .find(|blame| blame.node == BIND_ID)
        .map(|blame| blame.reasons.clone())
        .unwrap_or_default()
}

fn bind_established(evaluation: &Evaluation) -> bool {
    evaluation
        .nodes
        .iter()
        .find(|node| node.id == BIND_ID)
        .expect("the bind has a verdict")
        .established
}

#[test]
fn matching_acceptance_and_all_required_passes_establish_the_bind() {
    // Table row: contract body A, matching acceptance, all required pass.
    let scratch = Scratch::new("established");
    let evidence = scratch.evidence(
        BODY_A,
        &[
            r#"{"case": "n=1", "outcome": "pass"}"#,
            r#"{"case": "n=2", "outcome": "pass"}"#,
        ],
    );
    let records = [acceptance_for(BODY_A, &["n=1", "n=2"])];

    let evaluation = run(&records, &evidence);

    assert!(bind_established(&evaluation));
    assert_eq!(bind_reasons(&evaluation), []);
}

#[test]
fn a_failing_required_execution_blames_the_evidence_not_the_acceptance() {
    // Table rows: matching acceptance + required fail; acceptance stays valid.
    let scratch = Scratch::new("failed");
    let evidence = scratch.evidence(
        BODY_A,
        &[
            r#"{"case": "n=1", "outcome": "pass"}"#,
            r#"{"case": "n=2", "outcome": "fail"}"#,
        ],
    );
    let records = [acceptance_for(BODY_A, &["n=1", "n=2"])];

    let evaluation = run(&records, &evidence);

    assert!(!bind_established(&evaluation));
    assert_eq!(
        bind_reasons(&evaluation),
        [BlameReason::EvidenceFailed {
            cases: vec!["n=2".to_owned()]
        }],
        "a test failure must not read as a stale or missing approval"
    );
}

#[test]
fn skipped_cancelled_and_missing_results_blame_incomplete_evidence() {
    // Table row: required case missing or skipped — insufficient, nonpass.
    let scratch = Scratch::new("incomplete");
    let evidence = scratch.evidence(
        BODY_A,
        &[
            r#"{"case": "a", "outcome": "skip"}"#,
            r#"{"case": "b", "outcome": "cancelled"}"#,
            r#"{"case": "c"}"#,
        ],
    );
    let records = [acceptance_for(BODY_A, &["a", "b", "c"])];

    let evaluation = run(&records, &evidence);

    assert!(!bind_established(&evaluation));
    assert_eq!(
        bind_reasons(&evaluation),
        [BlameReason::EvidenceIncomplete {
            cases: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
        }]
    );
}

#[test]
fn passing_evidence_without_acceptance_blames_the_missing_acceptance_only() {
    // Table row: passing evidence, no acceptance.
    let scratch = Scratch::new("no-approval");
    let evidence = scratch.evidence(BODY_A, &[r#"{"case": "default", "outcome": "pass"}"#]);

    let evaluation = run(&[], &evidence);

    assert!(!bind_established(&evaluation));
    assert_eq!(bind_reasons(&evaluation), [BlameReason::MissingAcceptance]);
}

#[test]
fn an_acceptance_of_the_old_body_is_stale_even_when_the_new_run_passes() {
    // Table row: body B imported; only A was accepted.
    let scratch = Scratch::new("stale-body");
    let evidence = scratch.evidence(BODY_B, &[r#"{"case": "default", "outcome": "pass"}"#]);
    let records = [acceptance_for(BODY_A, &["default"])];

    let evaluation = run(&records, &evidence);

    assert!(!bind_established(&evaluation));
    assert_eq!(
        bind_reasons(&evaluation),
        [BlameReason::ChangedSinceAccepted {
            by: vec![unsigned("iwata")]
        }],
        "a stale approval must not read as a test failure"
    );
}

#[test]
fn changing_the_required_case_set_stales_the_acceptance() {
    // The required set is part of the interface: silently adding a case (or
    // dropping a failing one) demands reacceptance even with the same body.
    let scratch = Scratch::new("stale-cases");
    let evidence = scratch.evidence(
        BODY_A,
        &[
            r#"{"case": "n=1", "outcome": "pass"}"#,
            r#"{"case": "n=2", "outcome": "pass"}"#,
        ],
    );
    let records = [acceptance_for(BODY_A, &["n=1"])];

    let evaluation = run(&records, &evidence);

    assert!(!bind_established(&evaluation));
    assert_eq!(
        bind_reasons(&evaluation),
        [BlameReason::ChangedSinceAccepted {
            by: vec![unsigned("iwata")]
        }]
    );
}

#[test]
fn a_new_failing_run_keeps_the_acceptance_valid_and_reports_both_causes_independently() {
    // Table row: same body A, new failing execution — acceptance stays valid,
    // and only the evidence cause is reported.
    let scratch = Scratch::new("fail-after-approve");
    let evidence = scratch.evidence(BODY_A, &[r#"{"case": "default", "outcome": "fail"}"#]);
    let records = [acceptance_for(BODY_A, &["default"])];

    let evaluation = run(&records, &evidence);

    assert!(!bind_established(&evaluation));
    assert_eq!(
        bind_reasons(&evaluation),
        [BlameReason::EvidenceFailed {
            cases: vec!["default".to_owned()]
        }]
    );
}

#[test]
fn an_absent_test_id_is_missing_evidence_not_an_input_error() {
    // Table row: referenced evidence is absent from the evidence imported.
    let scratch = Scratch::new("absent-test-id");
    let other = scratch.evidence_for(
        "tests/other.rs::another",
        BODY_A,
        &[r#"{"case": "default", "outcome": "pass"}"#],
    );
    let evaluation = run(&[], &other);

    assert!(!bind_established(&evaluation));
    assert_eq!(
        bind_reasons(&evaluation),
        [BlameReason::MissingEvidence {
            target: TEST_ID.to_owned()
        }]
    );
}

#[test]
fn a_project_that_imports_no_evidence_is_told_apart_from_evidence_that_lacks_the_test() {
    // Table row: no evidence file is configured at all.
    let evaluation = run(&[], &EvidenceSet::default());

    assert!(!bind_established(&evaluation));
    let reasons = bind_reasons(&evaluation);
    assert_eq!(
        reasons,
        [BlameReason::NoEvidenceConfigured {
            target: TEST_ID.to_owned()
        }]
    );
    // And the data for a program names the cause apart.
    assert_eq!(
        serde_json::to_value(&reasons[0]).expect("a reason serializes"),
        serde_json::json!({"cause": "no_evidence_configured", "target": TEST_ID})
    );
}

#[test]
fn the_loader_counts_a_named_file_as_configured_even_when_it_holds_no_test() {
    // Arrange: through the loader a project uses, an `[evidence]` section
    // that names no file, and one that names a file of no tests.
    let scratch = Scratch::new("empty-loadings");
    let none = evidence::load_files(&scratch.dir, &[], &inka_core::storage::DiskText)
        .expect("no file loads");
    fs::write(scratch.dir.join("empty.json"), r#"{"v": 1, "tests": []}"#)
        .expect("the evidence file should be writable");
    let empty = evidence::load_files(
        &scratch.dir,
        &[PathBuf::from("empty.json")],
        &inka_core::storage::DiskText,
    )
    .expect("a file of no tests loads");

    // Act & Assert: `files = []` imports no test evidence.
    assert!(!none.configured());
    assert_eq!(
        bind_reasons(&run(&[], &none)),
        [BlameReason::NoEvidenceConfigured {
            target: TEST_ID.to_owned()
        }]
    );
    // A named file imports evidence, which lacks the test.
    assert!(empty.configured());
    assert_eq!(
        bind_reasons(&run(&[], &empty)),
        [BlameReason::MissingEvidence {
            target: TEST_ID.to_owned()
        }]
    );
}

#[test]
fn a_veriq_bind_stays_unevaluated() {
    let mut view = bind_view();
    view.nodes[0].evidence = Some(Evidence {
        kind: EvidenceKind::Veriq,
        target: "aocs.verify_detumble".to_owned(),
    });

    let evaluation = evaluate(
        &view,
        &phases(),
        None,
        &Records::on_nodes_of(Vec::new()),
        &EvidenceSet::default(),
    )
    .expect("evaluation runs");

    assert!(!bind_established(&evaluation));
    assert_eq!(bind_reasons(&evaluation), [BlameReason::VeriqNotEvaluated]);
}

#[test]
fn the_same_body_under_a_different_test_id_stales_the_acceptance() {
    // Table row: same body under a different selected test-id — the identity
    // is part of the interface, so re-pointing the bind demands reacceptance.
    let scratch = Scratch::new("different-id");
    let renamed = "inka/tests/hash_props.rs::renamed";
    let evidence = scratch.evidence_for(
        renamed,
        BODY_A,
        &[r#"{"case": "default", "outcome": "pass"}"#],
    );
    let mut view = bind_view();
    view.nodes[0].evidence = Some(Evidence {
        kind: EvidenceKind::Test,
        target: renamed.to_owned(),
    });
    let records = [acceptance_for(BODY_A, &["default"])];

    let evaluation = evaluate(
        &view,
        &phases(),
        None,
        &Records::on_nodes_of(records.to_vec()),
        &evidence,
    )
    .expect("evaluation runs");

    assert!(!bind_established(&evaluation));
    assert_eq!(
        bind_reasons(&evaluation),
        [BlameReason::ChangedSinceAccepted {
            by: vec![unsigned("iwata")]
        }]
    );
}

/// An unsigned judge, as the records of these tests are made.
fn unsigned(reviewer: &str) -> inka_core::judge::Judge {
    inka_core::judge::Judge {
        reviewer: reviewer.to_owned(),
        display_name: None,
        frontend: Frontend::Review,
    }
}

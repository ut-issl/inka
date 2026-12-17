//! A project of format 2 in a temporary directory, for the tests that record
//! on an argument, edit it, and evaluate.

use std::fs;
use std::path::PathBuf;

use inka_core::argument::{Argument, load_argument};
use inka_core::eval::{BlameReason, Evaluation, HoldStanding, evaluate};
use inka_core::manifest::Format;
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Record, RecordFields};
use inka_core::record::v3::NodeFields;
use inka_core::recording::{self, Operation};
use inka_core::records::{self, RECORDS_DIR};
use inka_core::review::{DecideError, Reviewer};

/// One block in source form: its lists, then any further lines of its body.
pub fn block(kind: &str, id: &str, text: &str, supporters: &[&str], defeaters: &[&str]) -> String {
    block_with(kind, id, text, supporters, defeaters, &[])
}

pub fn block_with(
    kind: &str,
    id: &str,
    text: &str,
    supporters: &[&str],
    defeaters: &[&str],
    more: &[&str],
) -> String {
    let list = |name: &str, ids: &[&str]| {
        if ids.is_empty() {
            String::new()
        } else {
            format!("    {name}: {}\n", ids.join(", "))
        }
    };
    let more = more.join("\n    ");
    let more = if more.is_empty() {
        more
    } else {
        format!("    {more}\n")
    };
    format!(
        "{kind} {id} {{\n    ```\n    {text}\n    ```\n{}{}{more}}}\n\n",
        list("supporters", supporters),
        list("defeaters", defeaters),
    )
}

/// A fiat that lists nothing.
pub fn fiat(id: &str, text: &str) -> String {
    block("fiat", id, text, &[], &[])
}

/// A bind on the test evidence `evidence`, with its defeaters.
pub fn bind(id: &str, text: &str, evidence: &str, defeaters: &[&str]) -> String {
    let source = format!("test: \"{evidence}\"");
    let list = if defeaters.is_empty() {
        String::new()
    } else {
        format!("    defeaters: {}\n", defeaters.join(", "))
    };
    format!("bind {id} {{\n    ```\n    {text}\n    ```\n    {source}\n{list}}}\n\n")
}

/// The evidence every project here imports: one test that fails, one that
/// passes, and one that was skipped.
const EVIDENCE: &str = r#"{
  "v": 1,
  "tests": [
    { "id": "t::fails", "body": "fn fails() {}", "executions": [{ "case": "default", "outcome": "fail" }] },
    { "id": "t::passes", "body": "fn passes() {}", "executions": [{ "case": "default", "outcome": "pass" }] },
    { "id": "t::skipped", "body": "fn skipped() {}", "executions": [{ "case": "default", "outcome": "skip" }] }
  ]
}
"#;

pub struct Project {
    pub dir: tempfile::TempDir,
    /// A second for each record written, so that no two are the same record.
    clock: u32,
}

impl Project {
    /// A project of format 2 whose current phase is the first of `M1`, `M2`.
    pub fn new(argument: &[String]) -> Self {
        Self::in_phase("M1", argument)
    }

    pub fn in_phase(current: &str, argument: &[String]) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::write(dir.path().join("evidence.json"), EVIDENCE).expect("the evidence writes");
        fs::create_dir(dir.path().join("argument")).expect("the directory creates");
        let project = Self { dir, clock: 0 };
        project.phase(current);
        project.write(argument);
        project
    }

    /// Sets the current phase.
    pub fn phase(&self, current: &str) {
        fs::write(
            self.dir.path().join("inka.toml"),
            format!(
                "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\", \"M2\"]\n\
                 current = \"{current}\"\n\n[values]\nfiles = []\n\n[evidence]\n\
                 files = [\"evidence.json\"]\n"
            ),
        )
        .expect("the manifest writes");
    }

    /// Replaces the whole argument.
    pub fn write(&self, argument: &[String]) {
        fs::write(self.dir.path().join("argument/a.inka"), argument.concat())
            .expect("the argument writes");
    }

    pub fn store(&self) -> PathBuf {
        self.dir.path().join(RECORDS_DIR)
    }

    pub fn argument(&self) -> Argument {
        load_argument(self.dir.path())
            .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
    }

    fn now(&mut self) -> Timestamp {
        self.clock += 1;
        format!(
            "2026-12-07T08:{:02}:{:02}Z",
            self.clock / 60,
            self.clock % 60
        )
        .parse()
        .expect("a valid timestamp")
    }

    /// Applies `operation` for `approver`, through the rules every front end
    /// records through.
    pub fn apply(
        &mut self,
        approver: &str,
        operation: Operation,
    ) -> Result<Vec<Record>, DecideError> {
        let timestamp = self.now();
        self.apply_at(approver, operation, timestamp)
    }

    /// As [`Project::apply`], at an instant the test names: the same one
    /// twice, to say the same thing at the same time.
    pub fn apply_at(
        &mut self,
        approver: &str,
        operation: Operation,
        timestamp: Timestamp,
    ) -> Result<Vec<Record>, DecideError> {
        self.apply_signed(approver, None, operation, timestamp)
    }

    /// As [`Project::apply_at`], signing every record with `device` when
    /// one is given.
    #[allow(dead_code)]
    pub fn apply_signed(
        &mut self,
        approver: &str,
        device: Option<&inka_core::identity::Device>,
        operation: Operation,
        timestamp: Timestamp,
    ) -> Result<Vec<Record>, DecideError> {
        let argument = self.argument();
        let store = self.store();
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        let reviewer = Reviewer {
            storage: &storage,
            records_dir: &store,
            approver,
            phase: &argument.manifest.phases.current,
            policy_canonical: argument.policy_canonical.as_ref(),
            frontend: Frontend::Review,
            issuers: inka_core::identity::Issuers::shipped(),
            device,
        };
        recording::apply_to(&reviewer, &argument, None, operation, timestamp)
    }

    /// The defeaters a session of `approver`, unsigned, does not register
    /// since its hold would be left out by their `hold` rules.
    #[allow(dead_code)]
    pub fn unregistrable(&mut self, approver: &str) -> Vec<recording::Unregistrable> {
        let timestamp = self.now();
        let argument = self.argument();
        let store = self.store();
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        let reviewer = Reviewer {
            storage: &storage,
            records_dir: &store,
            approver,
            phase: &argument.manifest.phases.current,
            policy_canonical: argument.policy_canonical.as_ref(),
            frontend: Frontend::Review,
            issuers: inka_core::identity::Issuers::shipped(),
            device: None,
        };
        recording::unregistrable(&reviewer, &argument, timestamp).expect("the records read")
    }

    /// The one record an operation that must be taken writes.
    pub fn record(&mut self, approver: &str, operation: Operation) -> Record {
        let shown = format!("{operation:?}");
        let mut written = self
            .apply(approver, operation)
            .unwrap_or_else(|error| panic!("{shown} is recorded: {error}"));
        assert_eq!(written.len(), 1, "{shown}");
        written.remove(0)
    }

    /// An accept or a resolved, by the side of the node.
    pub fn accept(&mut self, approver: &str, id: &str) -> Record {
        self.record(
            approver,
            Operation::Accept {
                target: id.to_owned(),
                comment: None,
            },
        )
    }

    /// Accepts every node `approver` has no acceptance of as it reads now.
    pub fn accept_all(&mut self, approver: &str) {
        let ids: Vec<String> = self
            .argument()
            .view
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect();
        for id in ids {
            self.accept(approver, &id);
        }
    }

    pub fn hold(&mut self, approver: &str, id: &str, comment: &str) -> Record {
        self.record(
            approver,
            Operation::Hold {
                target: id.to_owned(),
                comment: Some(comment.to_owned()),
            },
        )
    }

    pub fn release(&mut self, approver: &str, hold: &Record) -> Record {
        self.record(
            approver,
            Operation::Release {
                hold: hold.id(),
                comment: Some("no longer an objection".to_owned()),
            },
        )
    }

    /// Appends a record built in the test, past the rules, in the version
    /// the project's format reads: in a project of format 3 the fields make
    /// a record v3 on a node, which names no phase when `phase` is empty.
    pub fn append(&mut self, fields: RecordFields) -> Record {
        let timestamp = self.now();
        let format = load_argument(self.dir.path())
            .map_or_else(|_| Format::V2, |argument| argument.view.format);
        let record = match format {
            Format::V2 => Record::new(RecordFields {
                timestamp,
                ..fields
            }),
            Format::V3 => Record::new_v3(NodeFields {
                target: fields.target,
                view_hash: fields.view_hash,
                side: fields.side,
                label: fields.label,
                comment: fields.comment,
                re: fields.re,
                ancestors: fields.ancestors,
                tags: fields.tags,
                reviewer: fields.approver,
                timestamp,
                phase: (!fields.phase.is_empty()).then_some(fields.phase),
                until: fields.until,
                policy_hash: fields.policy_hash,
                frontend: fields.frontend,
                signature: fields.signature,
            }),
        }
        .expect("a valid record");
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        records::append(&storage, &self.store(), &record).expect("the record appends");
        record
    }

    /// The records on nodes, in the version the project's format reads.
    pub fn records(&self) -> Vec<Record> {
        let format = load_argument(self.dir.path())
            .map_or_else(|_| Format::V2, |argument| argument.view.format);
        records::load(
            &self.store(),
            format,
            inka_core::identity::Issuers::shipped(),
        )
        .expect("the store loads")
        .into_nodes()
    }

    pub fn evaluate(&self) -> Evaluation {
        let argument = self.argument();
        let records = records::load(
            &self.store(),
            argument.view.format,
            inka_core::identity::Issuers::shipped(),
        )
        .expect("the store loads");
        evaluate(
            &argument.view,
            &argument.manifest.phases,
            argument.policy.as_ref(),
            &records,
            &argument.evidence,
        )
        .expect("the argument evaluates")
    }
}

/// The ids of the nodes in a good state, sorted.
pub fn good(evaluation: &Evaluation) -> Vec<&str> {
    evaluation
        .nodes
        .iter()
        .filter(|node| node.established)
        .map(|node| node.id.as_str())
        .collect()
}

/// What blame says of the node named `id`; nothing when it is not blamed.
pub fn reasons(evaluation: &Evaluation, id: &str) -> Vec<BlameReason> {
    evaluation
        .blame
        .iter()
        .find(|blame| blame.node == id)
        .map(|blame| blame.reasons.clone())
        .unwrap_or_default()
}

/// The ids of the blamed nodes, sorted.
pub fn blamed(evaluation: &Evaluation) -> Vec<&str> {
    evaluation
        .blame
        .iter()
        .map(|blame| blame.node.as_str())
        .collect()
}

/// The ids of the nodes blame says are on hold, sorted.
pub fn on_hold(evaluation: &Evaluation) -> Vec<&str> {
    evaluation
        .blame
        .iter()
        .filter(|blame| {
            blame
                .reasons
                .iter()
                .any(|reason| matches!(reason, BlameReason::OnHold { .. }))
        })
        .map(|blame| blame.node.as_str())
        .collect()
}

/// The one unreleased hold of an evaluation.
pub fn the_hold(evaluation: &Evaluation) -> &HoldStanding {
    match evaluation.holds.as_slice() {
        [hold] => hold,
        holds => panic!("expected one unreleased hold, got {holds:?}"),
    }
}

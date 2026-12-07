//! The core run against the storage interface: on the in-memory
//! implementation made for tests, and — for the write that must not survive
//! a change — on the working tree as well.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use inka_core::approvals::{self, APPROVALS_DIR, StoreError};
use inka_core::argument::{Argument, load_argument_with};
use inka_core::local::LocalContent;
use inka_core::record::{Label, Record, RecordFields, Target, Timestamp};
use inka_core::review::{self, DecideError, Decision, Reviewer};
use inka_core::storage::{
    Entry, FileWrite, InMemory, LOCK_FILE, ReadState, ReadText, Storage, WorkingTree, WriteError,
};
use inka_core::view::Mode;
use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse};

const MANIFEST: &str = "[project]\nname = \"t\"\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = [\"values.toml\"]\n";
const VALUES: &str = "limit = 5\n";
const ROOT: &str = "objective root {\n    ```\n    stays under {$limit}\n    ```\n    children:\n        leaf\n}\n";
const LEAF: &str = "fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";

/// The files of a small project — a manifest, a values file, and an argument
/// of two nodes in two files — under the directory `dir`.
fn project_files(dir: &Path) -> [(PathBuf, &'static str); 4] {
    [
        (dir.join("inka.toml"), MANIFEST),
        (dir.join("values.toml"), VALUES),
        (dir.join("argument/root.inka"), ROOT),
        (dir.join("argument/leaf.inka"), LEAF),
    ]
}

/// The project directory of the in-memory projects. Nothing is on disk.
fn project_dir() -> &'static Path {
    Path::new("project")
}

fn in_memory_project() -> InMemory {
    let storage = InMemory::new();
    for (path, content) in project_files(project_dir()) {
        storage.put(path, content);
    }
    storage
}

fn working_tree_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
    for (path, content) in project_files(dir.path()) {
        fs::write(path, content).expect("the file is written");
    }
    dir
}

fn now() -> Timestamp {
    "2026-09-10T08:30:00Z".parse().expect("a valid timestamp")
}

fn approval() -> Decision {
    Decision::Approve { comment: None }
}

/// A line another approver's file would hold: here, a veto of the leaf.
fn decline_by(approver: &str, argument: &Argument) -> String {
    let leaf = argument.view.node("leaf").expect("the leaf exists");
    let fields = RecordFields {
        target: Target::new(Mode::Fiat, "leaf").expect("a valid target"),
        view_hash: review::current_hash(&argument.view, leaf, &argument.evidence)
            .expect("the leaf hashes"),
        approver: approver.to_owned(),
        key_id: approver.to_owned(),
        timestamp: now(),
        phase: "M1".to_owned(),
        until: None,
        policy_hash: None,
    };
    let record = Record::decline(fields, "hold: not before the review board".to_owned())
        .expect("a valid record");
    serde_json::to_string(&record).expect("a record serializes") + "\n"
}

/// Loads the project through `storage`, reads its records through it, and
/// records iwata's approval of the leaf — after `meanwhile` has had its turn
/// to change the project behind the core's back.
fn approve_leaf_after<S: Storage>(
    storage: &S,
    dir: &Path,
    meanwhile: impl FnOnce(&Argument),
) -> Result<Record, DecideError> {
    let argument = load_argument_with(dir, storage).expect("the project loads");
    let approvals_dir = dir.join(APPROVALS_DIR);
    approvals::load_dir_with(&approvals_dir, storage).expect("the records load");
    let reviewer = Reviewer {
        storage,
        approvals_dir: &approvals_dir,
        approver: "iwata",
        key_id: None,
        phase: &argument.manifest.phases.current,
    };

    meanwhile(&argument);

    review::decide(
        &reviewer,
        &argument.view,
        &argument.evidence,
        "leaf",
        None,
        approval(),
        now(),
    )
}

fn assert_changed(result: &Result<Record, DecideError>, expected: &Path) {
    assert!(
        matches!(
            result,
            Err(DecideError::Store(StoreError::Changed { path })) if path == expected
        ),
        "{result:?}"
    );
}

#[test]
fn the_core_loads_records_and_reads_back_a_project_held_in_memory() {
    // Arrange
    let storage = in_memory_project();
    let approvals_dir = project_dir().join(APPROVALS_DIR);

    // Act
    let record = approve_leaf_after(&storage, project_dir(), |_| {}).expect("the record writes");
    let again = approve_leaf_after(&storage, project_dir(), |_| {}).expect("the record writes");

    // Assert: both records are in the reviewer's file, one per line.
    assert_eq!(record.label(), Label::Approve);
    let line = |record: &Record| serde_json::to_string(record).expect("a record serializes");
    assert_eq!(
        storage.get(&approvals_dir.join("iwata.jsonl")),
        Some(format!("{}\n{}\n", line(&record), line(&again)).into_bytes())
    );
    let stored = approvals::load_dir_with(&approvals_dir, &storage).expect("the records load");
    assert_eq!(stored, [record, again]);
}

#[test]
fn a_file_that_is_not_a_record_is_written_through_the_same_operation() {
    // Arrange: the local view of the leaf, as the core computes it, stands in
    // for a stored local view; where one will be kept is not decided here.
    let storage = in_memory_project();
    let argument = load_argument_with(project_dir(), &storage).expect("the project loads");
    let leaf = argument.view.node("leaf").expect("the leaf exists");
    let content = serde_json::to_vec(&LocalContent::of(&argument.view, leaf))
        .expect("a local view serializes");
    let path = project_dir().join("views/leaf.json");

    // Act
    let result = storage.write(
        &storage.state(),
        &[FileWrite {
            path: &path,
            content: &content,
        }],
    );

    // Assert
    result.expect("nothing changed since the project was loaded");
    assert_eq!(storage.get(&path), Some(content));
}

#[test]
fn a_record_and_another_file_are_written_together_or_not_at_all() {
    // Arrange
    let storage = in_memory_project();
    load_argument_with(project_dir(), &storage).expect("the project loads");
    let state = storage.state();
    let record = project_dir().join("approvals/iwata.jsonl");
    let view = project_dir().join("views/leaf.json");
    let files = [
        FileWrite {
            path: &record,
            content: b"{}\n",
        },
        FileWrite {
            path: &view,
            content: b"{}",
        },
    ];
    storage.put(project_dir().join("values.toml"), "limit = 6\n");

    let unchanged = in_memory_project();
    load_argument_with(project_dir(), &unchanged).expect("the project loads");

    // Act
    let refused = storage.write(&state, &files);
    let written = unchanged.write(&unchanged.state(), &files);

    // Assert
    assert!(
        matches!(&refused, Err(WriteError::Changed { path }) if path.ends_with("values.toml")),
        "{refused:?}"
    );
    assert!(storage.get(&record).is_none() && storage.get(&view).is_none());
    written.expect("nothing changed since the project was loaded");
    assert!(unchanged.get(&record).is_some() && unchanged.get(&view).is_some());
}

#[test]
fn an_argument_file_edited_after_the_load_stops_the_record_in_memory() {
    // Arrange
    let storage = in_memory_project();
    let edited = project_dir().join("argument/leaf.inka");

    // Act
    let result = approve_leaf_after(&storage, project_dir(), |_| {
        storage.put(&edited, LEAF.replace("given", "read"));
    });

    // Assert
    assert_changed(&result, &edited);
    assert_eq!(
        storage.get(&project_dir().join("approvals/iwata.jsonl")),
        None
    );
}

#[test]
fn a_values_file_edited_after_the_load_stops_the_record_in_memory() {
    // Arrange
    let storage = in_memory_project();
    let edited = project_dir().join("values.toml");

    // Act
    let result = approve_leaf_after(&storage, project_dir(), |_| {
        storage.put(&edited, "limit = 6\n");
    });

    // Assert
    assert_changed(&result, &edited);
    assert_eq!(
        storage.get(&project_dir().join("approvals/iwata.jsonl")),
        None
    );
}

#[test]
fn a_new_approver_file_with_a_veto_in_it_stops_an_approval_computed_without_it_in_memory() {
    // Arrange
    let storage = in_memory_project();
    let approvals_dir = project_dir().join(APPROVALS_DIR);

    // Act
    let result = approve_leaf_after(&storage, project_dir(), |argument| {
        storage.put(
            approvals_dir.join("suzuki.jsonl"),
            decline_by("suzuki", argument),
        );
    });

    // Assert
    assert_changed(&result, &approvals_dir);
    assert_eq!(storage.get(&approvals_dir.join("iwata.jsonl")), None);
}

#[test]
fn an_argument_file_added_or_removed_after_the_load_stops_the_record_in_memory() {
    // Arrange
    let added = in_memory_project();
    let removed = in_memory_project();
    let argument_dir = project_dir().join("argument");

    // Act
    let after_adding = approve_leaf_after(&added, project_dir(), |_| {
        added.put(argument_dir.join("new.inka"), LEAF.replace("leaf", "new"));
    });
    let after_removing = approve_leaf_after(&removed, project_dir(), |_| {
        removed.remove(&argument_dir.join("root.inka"));
    });

    // Assert: the added file was never read, so the directory is what
    // changed; the removed one was, and is named itself.
    assert_changed(&after_adding, &argument_dir);
    assert_changed(&after_removing, &argument_dir.join("root.inka"));
    for storage in [&added, &removed] {
        assert_eq!(
            storage.get(&project_dir().join("approvals/iwata.jsonl")),
            None
        );
    }
}

/// Every file of the project under `dir` on disk, by sorted path, with its
/// content. The working tree's lock file is not one of them: any write,
/// refused or not, may leave it.
fn on_disk(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .expect("the directory lists")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.file_name().is_some_and(|name| name != LOCK_FILE))
        .collect();
    paths.sort();
    let mut found = Vec::new();
    for path in paths {
        if path.is_dir() {
            found.push((path.clone(), None));
            found.extend(on_disk(&path));
        } else {
            let content = fs::read(&path).expect("the file reads");
            found.push((path, Some(content)));
        }
    }
    found
}

#[test]
fn the_working_tree_records_a_decision_and_leaves_only_its_lock_file_behind() {
    // Arrange
    let dir = working_tree_project();
    let before = on_disk(dir.path());
    let storage = WorkingTree::new(dir.path());

    // Act
    let record = approve_leaf_after(&storage, dir.path(), |_| {}).expect("the record writes");
    let again = approve_leaf_after(&storage, dir.path(), |_| {}).expect("the record writes");

    // Assert: the approvals directory and the reviewer's file are all that
    // was added to the project — no temporary file — beside the empty lock
    // file in its root.
    let approvals_dir = dir.path().join(APPROVALS_DIR);
    let file = approvals_dir.join("iwata.jsonl");
    let line = |record: &Record| serde_json::to_string(record).expect("a record serializes");
    let mut expected = before;
    expected.push((approvals_dir, None));
    expected.push((
        file,
        Some(format!("{}\n{}\n", line(&record), line(&again)).into_bytes()),
    ));
    expected.sort();
    assert_eq!(on_disk(dir.path()), expected);
    let lock = fs::read(dir.path().join(LOCK_FILE)).expect("the lock file stays");
    assert_eq!(lock, b"");
}

#[test]
fn a_file_edited_after_the_load_stops_the_record_in_the_working_tree() {
    // Arrange
    let dir = working_tree_project();
    let storage = WorkingTree::new(dir.path());
    let edited = dir.path().join("argument/leaf.inka");

    // Act
    let mut after_edit = Vec::new();
    let result = approve_leaf_after(&storage, dir.path(), |_| {
        fs::write(&edited, LEAF.replace("given", "read")).expect("the file is edited");
        after_edit = on_disk(dir.path());
    });

    // Assert
    assert_changed(&result, &edited);
    assert_eq!(on_disk(dir.path()), after_edit);
}

#[test]
fn a_new_approver_file_with_a_veto_in_it_stops_an_approval_in_the_working_tree() {
    // Arrange: iwata has a record already, so the approvals directory exists
    // when the project is read.
    let dir = working_tree_project();
    approve_leaf_after(&WorkingTree::new(dir.path()), dir.path(), |_| {})
        .expect("the record writes");
    let storage = WorkingTree::new(dir.path());
    let approvals_dir = dir.path().join(APPROVALS_DIR);

    // Act
    let mut after_adding = Vec::new();
    let result = approve_leaf_after(&storage, dir.path(), |argument| {
        fs::write(
            approvals_dir.join("suzuki.jsonl"),
            decline_by("suzuki", argument),
        )
        .expect("the file is added");
        after_adding = on_disk(dir.path());
    });

    // Assert
    assert_changed(&result, &approvals_dir);
    assert_eq!(on_disk(dir.path()), after_adding);
}

#[test]
fn an_approver_file_removed_after_the_load_stops_the_record_in_the_working_tree() {
    // Arrange: suzuki's file is there when the records are read.
    let dir = working_tree_project();
    let approvals_dir = dir.path().join(APPROVALS_DIR);
    fs::create_dir(&approvals_dir).expect("the directory is created");
    let theirs = approvals_dir.join("suzuki.jsonl");
    fs::write(&theirs, "").expect("the file is written");
    let storage = WorkingTree::new(dir.path());

    // Act
    let mut after_removing = Vec::new();
    let result = approve_leaf_after(&storage, dir.path(), |_| {
        fs::remove_file(&theirs).expect("the file is removed");
        after_removing = on_disk(dir.path());
    });

    // Assert
    assert_changed(&result, &theirs);
    assert_eq!(on_disk(dir.path()), after_removing);
}

/// A storage whose project is edited by someone else at the last moment:
/// after the core has read it and decided to write, before the write.
struct EditedBeforeWrite<'a> {
    inner: &'a InMemory,
    /// The file the other writer replaces, and what with.
    path: PathBuf,
    content: String,
}

impl ReadText for EditedBeforeWrite<'_> {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.inner.read(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        self.inner.list(dir)
    }
}

impl Storage for EditedBeforeWrite<'_> {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.inner.state()
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.inner.put(&self.path, self.content.clone());
        self.inner.write(state, files)
    }
}

fn request(storage: &InMemory) -> DecisionRequest {
    let argument = load_argument_with(project_dir(), storage).expect("the project loads");
    let leaf = argument.view.node("leaf").expect("the leaf exists");
    DecisionRequest {
        target: "leaf".to_owned(),
        view_hash: review::current_hash(&argument.view, leaf, &argument.evidence)
            .expect("the leaf hashes")
            .to_string(),
        decision: DecisionData::Approve { comment: None },
    }
}

#[test]
fn a_decision_from_a_page_is_recorded_through_the_storage_it_is_given() {
    // Arrange
    let storage = in_memory_project();
    let request = request(&storage);

    // Act
    let response = wire::decide_with(&storage, project_dir(), "iwata", None, request, now());

    // Assert
    assert_eq!(response, DecisionResponse::Recorded);
    let stored = approvals::load_dir_with(&project_dir().join(APPROVALS_DIR), &storage)
        .expect("the records load");
    assert_eq!(stored.len(), 1);
}

#[test]
fn a_decision_from_a_page_fails_when_the_project_is_edited_after_its_hash_was_compared() {
    // Arrange
    let files = in_memory_project();
    let request = request(&files);
    let storage = EditedBeforeWrite {
        inner: &files,
        path: project_dir().join("argument/leaf.inka"),
        content: LEAF.replace("given", "read"),
    };

    // Act
    let response = wire::decide_with(&storage, project_dir(), "iwata", None, request, now());

    // Assert
    assert!(
        matches!(&response, DecisionResponse::Failed { message } if message.contains("leaf.inka")),
        "{response:?}"
    );
    assert_eq!(
        files.get(&project_dir().join("approvals/iwata.jsonl")),
        None
    );
}

#[test]
fn a_decision_from_a_page_fails_when_another_approver_s_file_gains_a_line_meanwhile() {
    // Arrange: suzuki has a record already; a second one lands in the same
    // file after the page's decision was computed and before it is written.
    let files = in_memory_project();
    let request = request(&files);
    let argument = load_argument_with(project_dir(), &in_memory_project()).expect("it loads");
    let theirs = project_dir().join("approvals/suzuki.jsonl");
    let before = decline_by("suzuki", &argument);
    files.put(&theirs, before.clone());
    let storage = EditedBeforeWrite {
        inner: &files,
        path: theirs.clone(),
        content: before.repeat(2),
    };

    // Act
    let response = wire::decide_with(&storage, project_dir(), "iwata", None, request, now());

    // Assert
    assert_eq!(
        response,
        DecisionResponse::Failed {
            message: "project/approvals/suzuki.jsonl changed after it was read; nothing was \
                      recorded"
                .to_owned()
        }
    );
    assert_eq!(
        files.get(&project_dir().join("approvals/iwata.jsonl")),
        None
    );
    assert_eq!(files.get(&theirs), Some(before.repeat(2).into_bytes()));
}

#[test]
fn a_decision_from_a_page_is_refused_while_another_approver_s_file_does_not_read() {
    // Arrange
    let storage = in_memory_project();
    let request = request(&storage);
    storage.put(project_dir().join("approvals/suzuki.jsonl"), "not json\n");

    // Act
    let response = wire::decide_with(&storage, project_dir(), "iwata", None, request, now());

    // Assert
    assert!(
        matches!(&response, DecisionResponse::Refused { message } if message.contains("suzuki.jsonl:1")),
        "{response:?}"
    );
    assert_eq!(
        storage.get(&project_dir().join("approvals/iwata.jsonl")),
        None
    );
}

#[test]
fn every_later_decision_through_a_reading_the_project_changed_under_fails_the_same_way() {
    // Arrange: one reading kept across decisions, as `inka review` keeps
    // one for its interactive session.
    let dir = working_tree_project();
    let storage = WorkingTree::new(dir.path());
    let edited = dir.path().join("values.toml");
    let message = format!(
        "{} changed after it was read; nothing was recorded",
        edited.display()
    );

    // Act
    let first = approve_leaf_after(&storage, dir.path(), |_| {
        fs::write(&edited, "limit = 6\n").expect("the file is edited");
    });
    let second = approve_leaf_after(&storage, dir.path(), |_| {});
    let afresh = approve_leaf_after(&WorkingTree::new(dir.path()), dir.path(), |_| {});

    // Assert
    for result in [first, second] {
        assert_eq!(
            result.expect_err("the reading is stale").to_string(),
            message
        );
    }
    afresh.expect("a new reading sees the project as it is");
}

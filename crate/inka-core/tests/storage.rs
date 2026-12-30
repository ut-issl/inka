//! The core run against the storage interface: on the in-memory
//! implementation made for tests, and — for the write that must not survive
//! a change — on the working tree as well.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use inka_core::argument::{Argument, load_argument_with};
use inka_core::graph::Side;
use inka_core::hash::ViewHash;
use inka_core::local::LocalContent;
use inka_core::record::node::{self, Frontend};
use inka_core::record::{Target, Timestamp};
use inka_core::records::{self, RECORDS_DIR, StoreError};
use inka_core::review::{self, DecideError, Expected, Operation, Reviewer};
use inka_core::storage::{
    Entry, FileWrite, InMemory, LOCK_FILE, Pinned, Read, ReadState, ReadText, Storage, WorkingTree,
    WriteError,
};
use inka_core::view::Mode;
use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse};

mod common;

const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = [\"values.toml\"]\n";
const VALUES: &str = "limit = 5\n";
const ROOT: &str = "objective root {\n    ```\n    stays under {$limit}\n    ```\n    supporters:\n        leaf\n}\n";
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

/// The hash a decision on the leaf names: the one its page shows. The page
/// is generated against a store of its own, with no record in it, so that
/// nothing is read through the storage of the test.
fn leaf_hash(argument: &Argument) -> ViewHash {
    let page = review::page(
        argument,
        Path::new("no-records"),
        &InMemory::new(),
        None,
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page generates");
    let leaf = page.queue.items.iter().find(|item| item.id == "leaf");
    leaf.expect("the leaf is queued").current_hash
}

/// A line another approver's file would hold: here, an accept of the leaf,
/// which stops no accept of iwata's by what it says.
fn record_of(approver: &str, argument: &Argument) -> String {
    let record = node::Record::new(inka_core::record::node::NodeFields {
        target: Target::new(Mode::Fiat, "leaf").expect("a valid target"),
        view_hash: leaf_hash(argument),
        side: Side::Pro,
        label: node::Label::Accept,
        comment: None,
        re: None,
        ancestors: vec![["root".to_owned(), "leaf".to_owned()]],
        tags: Vec::new(),
        reviewer: approver.to_owned(),
        timestamp: now(),
        phase: None,
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record");
    serde_json::to_string(&record).expect("a record serializes") + "\n"
}

/// Loads the project through `storage`, reads its records through it, and
/// records iwata's accept of the leaf — after `meanwhile` has had its turn
/// to change the project behind the core's back.
fn accept_leaf_after<S: Storage>(
    storage: &S,
    dir: &Path,
    meanwhile: impl FnOnce(&Argument),
) -> Result<node::Record, DecideError> {
    let argument = load_argument_with(dir, storage).expect("the project loads");
    let records_dir = dir.join(RECORDS_DIR);
    records::load_with(
        &records_dir,
        storage,
        inka_core::identity::Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the records load");
    let reviewer = Reviewer {
        storage,
        records_dir: &records_dir,
        approver: "iwata",
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };

    meanwhile(&argument);

    review::apply(
        &reviewer,
        dir,
        &argument,
        Expected::default(),
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
            until: None,
        },
        now(),
    )
    .map(|written| {
        let mut written = written.into_nodes();
        written.remove(0)
    })
}

fn assert_changed(result: &Result<node::Record, DecideError>, expected: &Path) {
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
    let records_dir = project_dir().join(RECORDS_DIR);

    // Act: an accept, and the same accept again with a reason, which a
    // second record on the target must give.
    let record = accept_leaf_after(&storage, project_dir(), |_| {}).expect("the record writes");

    // Assert: the record is in the reviewer's file, and reads back.
    assert_eq!(record.label(), node::Label::Accept);
    let line = serde_json::to_string(&record).expect("a record serializes");
    assert_eq!(
        storage.get(&records_dir.join("iwata.jsonl")),
        Some(format!("{line}\n").into_bytes())
    );
    let stored = records::load_with(
        &records_dir,
        &storage,
        inka_core::identity::Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the records load");
    assert_eq!(stored, [record]);
}

#[test]
fn a_file_that_is_not_a_record_is_written_through_the_same_operation() {
    // Arrange: the local view of the leaf, as the core computes it, stands in
    // for a stored local view; where one will be kept is not decided here.
    let storage = in_memory_project();
    let argument = load_argument_with(project_dir(), &storage).expect("the project loads");
    let leaf = argument.view.node("leaf").expect("the leaf exists");
    let content = serde_json::to_vec(&LocalContent::of(&argument.view, &argument.evidence, leaf))
        .expect("a local view serializes");
    let path = project_dir().join("views/leaf.json");

    // Act
    let result = storage.write(
        &storage.state(),
        &[FileWrite {
            path: &path,
            content: &content,
            within: None,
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
    let record = project_dir().join("records/iwata.jsonl");
    let view = project_dir().join("views/leaf.json");
    let files = [
        FileWrite {
            path: &record,
            content: b"{}\n",
            within: None,
        },
        FileWrite {
            path: &view,
            content: b"{}",
            within: None,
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
    let result = accept_leaf_after(&storage, project_dir(), |_| {
        storage.put(&edited, LEAF.replace("given", "read"));
    });

    // Assert
    assert_changed(&result, &edited);
    assert_eq!(
        storage.get(&project_dir().join("records/iwata.jsonl")),
        None
    );
}

#[test]
fn a_values_file_edited_after_the_load_stops_the_record_in_memory() {
    // Arrange
    let storage = in_memory_project();
    let edited = project_dir().join("values.toml");

    // Act
    let result = accept_leaf_after(&storage, project_dir(), |_| {
        storage.put(&edited, "limit = 6\n");
    });

    // Assert
    assert_changed(&result, &edited);
    assert_eq!(
        storage.get(&project_dir().join("records/iwata.jsonl")),
        None
    );
}

#[test]
fn a_new_approver_file_stops_an_acceptance_computed_without_it_in_memory() {
    // Arrange
    let storage = in_memory_project();
    let records_dir = project_dir().join(RECORDS_DIR);

    // Act
    let result = accept_leaf_after(&storage, project_dir(), |argument| {
        storage.put(
            records_dir.join("suzuki.jsonl"),
            record_of("suzuki", argument),
        );
    });

    // Assert
    assert_changed(&result, &records_dir);
    assert_eq!(storage.get(&records_dir.join("iwata.jsonl")), None);
}

#[test]
fn an_argument_file_added_or_removed_after_the_load_stops_the_record_in_memory() {
    // Arrange
    let added = in_memory_project();
    let removed = in_memory_project();
    let argument_dir = project_dir().join("argument");

    // Act
    let after_adding = accept_leaf_after(&added, project_dir(), |_| {
        added.put(argument_dir.join("new.inka"), LEAF.replace("leaf", "new"));
    });
    let after_removing = accept_leaf_after(&removed, project_dir(), |_| {
        removed.remove(&argument_dir.join("root.inka"));
    });

    // Assert: the added file was never read, so the directory is what
    // changed; the removed one was, and is named itself.
    assert_changed(&after_adding, &argument_dir);
    assert_changed(&after_removing, &argument_dir.join("root.inka"));
    for storage in [&added, &removed] {
        assert_eq!(
            storage.get(&project_dir().join("records/iwata.jsonl")),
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
    let record = accept_leaf_after(&storage, dir.path(), |_| {}).expect("the record writes");

    // Assert: the records directory, the reviewer's file, and the view the
    // record names are all that was added to the project — no temporary
    // file — beside the empty lock file in its root.
    let records_dir = dir.path().join(RECORDS_DIR);
    let views_dir = records_dir.join(records::VIEWS_DIR);
    let hash = record.view_hash().to_string();
    let hex = hash.rsplit(':').next().expect("a digest");
    let view = views_dir.join(format!("{hex}.json"));
    let line = serde_json::to_string(&record).expect("a record serializes");
    let mut expected = before;
    expected.push((records_dir.clone(), None));
    expected.push((
        records_dir.join("iwata.jsonl"),
        Some(format!("{line}\n").into_bytes()),
    ));
    expected.push((views_dir, None));
    expected.push((
        view.clone(),
        Some(fs::read(&view).expect("the view is written")),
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
    let result = accept_leaf_after(&storage, dir.path(), |_| {
        fs::write(&edited, LEAF.replace("given", "read")).expect("the file is edited");
        after_edit = on_disk(dir.path());
    });

    // Assert
    assert_changed(&result, &edited);
    assert_eq!(on_disk(dir.path()), after_edit);
}

#[test]
fn a_new_approver_file_stops_an_acceptance_in_the_working_tree() {
    // Arrange: the records directory exists when the project is read.
    let dir = working_tree_project();
    let records_dir = dir.path().join(RECORDS_DIR);
    fs::create_dir(&records_dir).expect("the directory is created");
    let storage = WorkingTree::new(dir.path());

    // Act
    let mut after_adding = Vec::new();
    let result = accept_leaf_after(&storage, dir.path(), |argument| {
        fs::write(
            records_dir.join("suzuki.jsonl"),
            record_of("suzuki", argument),
        )
        .expect("the file is added");
        after_adding = on_disk(dir.path());
    });

    // Assert
    assert_changed(&result, &records_dir);
    assert_eq!(on_disk(dir.path()), after_adding);
}

#[test]
fn an_approver_file_removed_after_the_load_stops_the_record_in_the_working_tree() {
    // Arrange: suzuki's file is there when the records are read.
    let dir = working_tree_project();
    let records_dir = dir.path().join(RECORDS_DIR);
    fs::create_dir(&records_dir).expect("the directory is created");
    let theirs = records_dir.join("suzuki.jsonl");
    fs::write(&theirs, "").expect("the file is written");
    let storage = WorkingTree::new(dir.path());

    // Act
    let mut after_removing = Vec::new();
    let result = accept_leaf_after(&storage, dir.path(), |_| {
        fs::remove_file(&theirs).expect("the file is removed");
        after_removing = on_disk(dir.path());
    });

    // Assert: the record's own listing of the directory is the first read
    // to disagree with what the load saw.
    assert_changed(&result, &records_dir);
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

/// A storage that fails in one chosen way and is otherwise `inner`.
struct Failing<'a> {
    inner: &'a InMemory,
    failure: Failure,
}

enum Failure {
    /// Listing this directory is refused.
    Unlistable(PathBuf),
    /// Every write finds this lock held.
    Locked(PathBuf),
}

impl ReadText for Failing<'_> {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.inner.read(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        match &self.failure {
            Failure::Unlistable(refused) if refused == dir => {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            }
            _ => self.inner.list(dir),
        }
    }
}

impl Storage for Failing<'_> {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.inner.state()
    }

    fn take_in(&self, state: &mut Self::State, read: Read<'_>) {
        self.inner.take_in(state, read);
    }

    fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]) {
        self.inner.take_in_written(state, files);
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        match &self.failure {
            Failure::Locked(path) => Err(WriteError::Locked { path: path.clone() }),
            Failure::Unlistable(_) => self.inner.write(state, files),
        }
    }
}

/// An accept of the fiat `id` by `approver`, at `hash`, which need not be
/// real.
fn accept_by(approver: &str, id: &str, hash: &str) -> node::Record {
    node::Record::new(inka_core::record::node::NodeFields {
        target: Target::new(Mode::Fiat, id).expect("a valid target"),
        view_hash: hash.parse().expect("a valid digest"),
        side: Side::Pro,
        label: node::Label::Accept,
        comment: None,
        re: None,
        ancestors: Vec::new(),
        tags: Vec::new(),
        reviewer: approver.to_owned(),
        timestamp: now(),
        phase: Some("M1".to_owned()),
        until: None,
        policy_hash: None,
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record")
}

/// An accept of the leaf by `approver`, at a hash that need not be real.
fn record_by(approver: &str) -> node::Record {
    accept_by(
        approver,
        "leaf",
        "sha256:59481b66866b8ca5f21be852caa2f692a757841d5f58221fa189b2e12a6b42a5",
    )
}

/// A second record of `approver`'s, on another node than [`record_by`]'s.
fn another_record_by(approver: &str) -> node::Record {
    accept_by(
        approver,
        "doubt",
        "sha256:6bb1d1b6c9d6bd4bf9f74a1d0f7b0b1c5c7ab9b0b0e1d1c3d1ae8d8e2c3f4a5b",
    )
}

#[test]
fn a_pinned_storage_writes_again_after_its_own_write() {
    // Arrange: a project with nothing read yet, and nothing recorded.
    let files = InMemory::new();
    let records_dir = project_dir().join(RECORDS_DIR);
    let pinned = Pinned::new(&files);

    // Act: two records, one after the other, through the one pin.
    records::append(&pinned, &records_dir, &record_by("iwata")).expect("the first is appended");
    let second = records::append(&pinned, &records_dir, &another_record_by("iwata"));

    // Assert: the second write is conditional on the first, not refused by it.
    second.expect("the second is appended");
    let content = files
        .get(&records_dir.join("iwata.jsonl"))
        .expect("the file is there");
    assert_eq!(
        String::from_utf8(content).expect("text"),
        line_of(&record_by("iwata")) + &line_of(&another_record_by("iwata"))
    );
}

#[test]
fn a_pinned_storage_after_its_own_write_still_ignores_what_another_writer_wrote() {
    // Arrange: one record through the pin; then another writer appends to
    // another file of the same directory through the storage itself.
    let files = InMemory::new();
    let records_dir = project_dir().join(RECORDS_DIR);
    let pinned = Pinned::new(&files);
    records::append(&pinned, &records_dir, &record_by("iwata")).expect("the first is appended");
    records::append(&files, &records_dir, &record_by("sato")).expect("another writer appends");

    // Act
    let second = records::append(&pinned, &records_dir, &another_record_by("iwata"));

    // Assert: only its own write was taken in.
    assert!(
        matches!(second, Err(StoreError::Changed { .. })),
        "{second:?}"
    );
}

fn line_of(record: &node::Record) -> String {
    serde_json::to_string(record).expect("a record serializes") + "\n"
}

#[test]
fn a_record_is_not_appended_to_a_directory_that_cannot_be_listed() {
    // Arrange
    let files = InMemory::new();
    let records_dir = project_dir().join(RECORDS_DIR);
    let file = records_dir.join("iwata.jsonl");
    let before = line_of(&record_by("iwata"));
    files.put(&file, before.clone());
    let storage = Failing {
        inner: &files,
        failure: Failure::Unlistable(records_dir.clone()),
    };

    // Act
    let result = records::append(&storage, &records_dir, &record_by("iwata"));

    // Assert
    assert!(
        matches!(
            &result,
            Err(StoreError::Read { path, source })
                if path == &records_dir && source.kind() == io::ErrorKind::PermissionDenied
        ),
        "{result:?}"
    );
    assert_eq!(files.get(&file), Some(before.into_bytes()));
}

#[test]
fn a_record_is_appended_to_a_directory_that_does_not_exist_yet() {
    // Arrange
    let storage = InMemory::new();
    let records_dir = project_dir().join(RECORDS_DIR);
    let record = record_by("iwata");

    // Act
    let result = records::append(&storage, &records_dir, &record);

    // Assert
    result.expect("a missing directory is a project with no record yet");
    assert_eq!(
        storage.get(&records_dir.join("iwata.jsonl")),
        Some(line_of(&record).into_bytes())
    );
}

#[test]
fn a_record_that_meets_a_lock_another_writer_keeps_fails_as_locked_and_changes_nothing() {
    // Arrange
    let files = InMemory::new();
    let records_dir = project_dir().join(RECORDS_DIR);
    let file = records_dir.join("iwata.jsonl");
    let before = line_of(&record_by("iwata"));
    files.put(&file, before.clone());
    let lock = project_dir().join(LOCK_FILE);
    let storage = Failing {
        inner: &files,
        failure: Failure::Locked(lock.clone()),
    };

    // Act
    let result = records::append(&storage, &records_dir, &record_by("iwata"));

    // Assert
    assert!(
        matches!(&result, Err(StoreError::Locked { path }) if path == &lock),
        "{result:?}"
    );
    assert_eq!(files.get(&file), Some(before.into_bytes()));
}

/// A storage through which a second append to the same file is started
/// while the first has read the file and not yet written it.
struct SecondAppendAfterRead {
    inner: Arc<InMemory>,
    records_dir: PathBuf,
    second: node::Record,
    /// The second append, once started.
    started: Mutex<Option<JoinHandle<Result<(), StoreError>>>>,
}

impl ReadText for SecondAppendAfterRead {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let outcome = self.inner.read(path);
        let mut started = self.started.lock().expect("the lock is not poisoned");
        if started.is_none() {
            let inner = Arc::clone(&self.inner);
            let (records_dir, second) = (self.records_dir.clone(), self.second.clone());
            let (done, finished) = mpsc::channel();
            *started = Some(std::thread::spawn(move || {
                let result = records::append(&*inner, &records_dir, &second);
                let _ = done.send(());
                result
            }));
            // Long enough for the second append to finish if nothing holds
            // it back, which is the interleaving that would lose its record.
            let _ = finished.recv_timeout(Duration::from_millis(300));
        }
        outcome
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        self.inner.list(dir)
    }
}

impl Storage for SecondAppendAfterRead {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.inner.state()
    }

    fn take_in(&self, state: &mut Self::State, read: Read<'_>) {
        self.inner.take_in(state, read);
    }

    fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]) {
        self.inner.take_in_written(state, files);
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.inner.write(state, files)
    }
}

#[test]
fn two_appends_at_once_through_one_storage_both_keep_their_record() {
    // Arrange
    let files = Arc::new(InMemory::new());
    let records_dir = project_dir().join(RECORDS_DIR);
    let file = records_dir.join("iwata.jsonl");
    let (first, second) = (record_by("iwata"), record_by("iwata"));
    let storage = SecondAppendAfterRead {
        inner: Arc::clone(&files),
        records_dir: records_dir.clone(),
        second: second.clone(),
        started: Mutex::new(None),
    };

    // Act: the first append reads the file; the second is started there.
    let first_result = records::append(&storage, &records_dir, &first);
    let second_result = storage
        .started
        .lock()
        .expect("the lock is not poisoned")
        .take()
        .expect("the second append was started")
        .join()
        .expect("the append does not panic");

    // Assert: neither replaced the file without the other's line.
    first_result.expect("the first record appends");
    second_result.expect("the second record appends");
    assert_eq!(
        files.get(&file),
        Some((line_of(&first) + &line_of(&second)).into_bytes())
    );
}

impl Storage for EditedBeforeWrite<'_> {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.inner.state()
    }

    fn take_in(&self, state: &mut Self::State, read: Read<'_>) {
        self.inner.take_in(state, read);
    }

    fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]) {
        self.inner.take_in_written(state, files);
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.inner.put(&self.path, self.content.clone());
        self.inner.write(state, files)
    }
}

fn request(storage: &InMemory) -> DecisionRequest {
    let argument = load_argument_with(project_dir(), storage).expect("the project loads");
    DecisionRequest {
        target: Some("leaf".to_owned()),
        view_hash: Some(leaf_hash(&argument).to_string()),
        side: Some(Side::Pro),
        decision: DecisionData::Accept {
            comment: None,
            until: None,
        },
    }
}

#[test]
fn a_decision_from_a_page_is_recorded_through_the_storage_it_is_given() {
    // Arrange
    let storage = in_memory_project();
    let request = request(&storage);

    // Act
    let response = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        request,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert
    assert!(matches!(response, DecisionResponse::Recorded { .. }));
    let stored = records::load_with(
        &project_dir().join(RECORDS_DIR),
        &storage,
        inka_core::identity::Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the records load");
    assert_eq!(stored.len(), 1);
}

#[test]
fn a_decision_from_a_page_answers_changed_when_the_project_is_edited_after_its_hash_was_compared() {
    // Arrange
    let files = in_memory_project();
    let request = request(&files);
    let storage = EditedBeforeWrite {
        inner: &files,
        path: project_dir().join("argument/leaf.inka"),
        content: LEAF.replace("given", "read"),
    };

    // Act
    let response = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        request,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert: the page is told to read the project again.
    assert_eq!(response, DecisionResponse::Changed);
    assert_eq!(files.get(&project_dir().join("records/iwata.jsonl")), None);
}

#[test]
fn a_decision_from_a_page_answers_changed_when_another_approver_s_file_gains_a_line_meanwhile() {
    // Arrange: suzuki has a record already; a second one lands in the same
    // file after the page's decision was computed and before it is written.
    let files = in_memory_project();
    let request = request(&files);
    let argument = load_argument_with(project_dir(), &in_memory_project()).expect("it loads");
    let theirs = project_dir().join("records/suzuki.jsonl");
    let before = record_of("suzuki", &argument);
    files.put(&theirs, before.clone());
    let storage = EditedBeforeWrite {
        inner: &files,
        path: theirs.clone(),
        content: before.repeat(2),
    };

    // Act
    let response = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        request,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert: the page is told to read the project again.
    assert_eq!(response, DecisionResponse::Changed);
    assert_eq!(files.get(&project_dir().join("records/iwata.jsonl")), None);
    assert_eq!(files.get(&theirs), Some(before.repeat(2).into_bytes()));
}

#[test]
fn a_decision_from_a_page_is_refused_while_another_approver_s_file_does_not_read() {
    // Arrange
    let storage = in_memory_project();
    let request = request(&storage);
    storage.put(project_dir().join("records/suzuki.jsonl"), "not json\n");

    // Act
    let response = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        request,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert
    assert!(
        matches!(&response, DecisionResponse::Refused { message, .. } if message.contains("suzuki.jsonl:1")),
        "{response:?}"
    );
    assert_eq!(
        storage.get(&project_dir().join("records/iwata.jsonl")),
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
    let first = accept_leaf_after(&storage, dir.path(), |_| {
        fs::write(&edited, "limit = 6\n").expect("the file is edited");
    });
    let second = accept_leaf_after(&storage, dir.path(), |_| {});
    let afresh = accept_leaf_after(&WorkingTree::new(dir.path()), dir.path(), |_| {});

    // Assert
    for result in [first, second] {
        assert_eq!(
            result.expect_err("the reading is stale").to_string(),
            message
        );
    }
    afresh.expect("a new reading sees the project as it is");
}

#[test]
fn a_decision_from_a_page_answers_failed_when_the_storage_stays_locked() {
    // Arrange
    let files = in_memory_project();
    let request = request(&files);
    let storage = Failing {
        inner: &files,
        failure: Failure::Locked(project_dir().join(LOCK_FILE)),
    };

    // Act
    let response = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        request,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert: nothing on the page is out of date, so it is not `changed`.
    assert!(
        matches!(&response, DecisionResponse::Failed { message, .. } if message.contains(LOCK_FILE)),
        "{response:?}"
    );
    assert_eq!(files.get(&project_dir().join("records/iwata.jsonl")), None);
}

/// A storage shared with another writer: once the decision has checked the
/// store and goes on to read its own file, a line is written to another
/// approver's file through the same storage, which takes it into its state.
struct WrittenThroughAfterTheCheck<'a> {
    inner: &'a InMemory,
    own: PathBuf,
    theirs: PathBuf,
    written: Cell<bool>,
}

impl ReadText for WrittenThroughAfterTheCheck<'_> {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if path == self.own && !self.written.replace(true) {
            let doubled = self.inner.get(&self.theirs).expect("their file").repeat(2);
            let write = FileWrite {
                path: &self.theirs,
                content: &doubled,
                within: None,
            };
            self.inner
                .write(&self.inner.state(), &[write])
                .expect("the other writer's write is sound");
        }
        self.inner.read(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        self.inner.list(dir)
    }
}

impl Storage for WrittenThroughAfterTheCheck<'_> {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.inner.state()
    }

    fn take_in(&self, state: &mut Self::State, read: Read<'_>) {
        self.inner.take_in(state, read);
    }

    fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]) {
        self.inner.take_in_written(state, files);
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.inner.write(state, files)
    }
}

#[test]
fn a_decision_from_a_page_answers_changed_when_a_record_is_written_through_its_own_storage() {
    // Arrange: suzuki has a record; the storage the decision is given is
    // shared, and a second record of suzuki's is written through it after
    // the decision has checked the store.
    let files = in_memory_project();
    let fresh = in_memory_project();
    let request = request(&fresh);
    let argument = load_argument_with(project_dir(), &fresh).expect("the project loads");
    let own = project_dir().join("records/iwata.jsonl");
    let theirs = project_dir().join("records/suzuki.jsonl");
    let before = record_of("suzuki", &argument);
    files.put(&theirs, before.clone());
    let storage = WrittenThroughAfterTheCheck {
        inner: &files,
        own: own.clone(),
        theirs: theirs.clone(),
        written: Cell::new(false),
    };

    // Act
    let response = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        request,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert: the record the check did not see stops the decision.
    assert_eq!(response, DecisionResponse::Changed);
    assert_eq!(files.get(&own), None);
    assert_eq!(files.get(&theirs), Some(before.repeat(2).into_bytes()));
}

#[test]
fn decisions_from_a_page_one_after_another_through_one_storage_are_all_recorded() {
    // Arrange
    let storage = in_memory_project();
    let request = request(&in_memory_project());

    let again = DecisionRequest {
        decision: DecisionData::Accept {
            comment: Some("still given".to_owned()),
            until: None,
        },
        ..request.clone()
    };

    // Act: the second, on a target iwata has judged, says why.
    let first = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        request,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );
    let second = wire::decide_with(
        &storage,
        project_dir(),
        "iwata",
        again,
        now(),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert
    assert!(matches!(first, DecisionResponse::Recorded { .. }));
    assert!(matches!(second, DecisionResponse::Recorded { .. }));
    let stored = records::load_with(
        &project_dir().join(RECORDS_DIR),
        &storage,
        inka_core::identity::Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the records load");
    assert_eq!(stored.len(), 2);
}

// --- Bounded reads -------------------------------------------------------------

/// A project directory with a file of ten bytes beside a record file.
fn tree_with_a_file() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let file = dir.path().join("figure.png");
    let record = dir.path().join("record.jsonl");
    fs::write(&file, b"0123456789").expect("the file is written");
    (dir, file, record)
}

/// Writes `record` through `storage` on the state `state`.
fn write_on<S: Storage>(storage: &S, state: &S::State, record: &Path) -> Result<(), WriteError> {
    storage.write(
        state,
        &[FileWrite {
            path: record,
            content: b"{}\n",
            within: None,
        }],
    )
}

#[test]
fn a_bounded_read_of_a_whole_file_is_in_the_state_of_a_working_tree() {
    // Arrange
    let (dir, file, record) = tree_with_a_file();
    let storage = WorkingTree::new(dir.path());

    // Act: the limit is above the length of the file, so the read is of
    // the whole file; the file then changes.
    let read = storage.read_up_to(&file, 11).expect("the file reads");
    let observed = storage.state().observed(&file);
    fs::write(&file, b"changed").expect("the file is written");
    let written = write_on(&storage, &storage.state(), &record);

    // Assert: the write is conditional on it, as after an ordinary read.
    assert_eq!(read, b"0123456789");
    assert!(observed);
    assert!(
        matches!(&written, Err(WriteError::Changed { path }) if *path == file),
        "{written:?}"
    );
    assert!(!record.exists());
}

#[test]
fn a_bounded_read_cut_short_is_not_in_the_state_of_a_working_tree() {
    // Arrange
    let (dir, file, record) = tree_with_a_file();
    let storage = WorkingTree::new(dir.path());

    // Act: the limit is at and below the length of the file: what is read
    // may not be all of it. The file then changes.
    let at_the_length = storage.read_up_to(&file, 10).expect("the file reads");
    let below = storage.read_up_to(&file, 4).expect("the file reads");
    let observed = storage.state().observed(&file);
    fs::write(&file, b"changed").expect("the file is written");
    let written = write_on(&storage, &storage.state(), &record);

    // Assert: the cut content is not noted as the content of the file, so
    // no write is held to it.
    assert_eq!(at_the_length, b"0123456789");
    assert_eq!(below, b"0123");
    assert!(!observed);
    written.expect("the write is not conditional on a file that was not read whole");
}

#[test]
fn a_bounded_read_through_a_pin_is_held_as_an_ordinary_read_is_when_it_is_whole() {
    // Arrange: one pin reads the file whole, another reads it cut short.
    let (dir, file, record) = tree_with_a_file();
    let storage = WorkingTree::new(dir.path());
    let whole = Pinned::new(&storage);
    let cut = Pinned::new(&storage);

    // Act
    let read_whole = whole.read_up_to(&file, 11).expect("the file reads");
    let read_cut = cut.read_up_to(&file, 4).expect("the file reads");
    let (held_whole, held_cut) = (whole.state().observed(&file), cut.state().observed(&file));
    fs::write(&file, b"changed").expect("the file is written");
    let after_whole = write_on(&whole, &whole.state(), &record);
    let after_cut = write_on(&cut, &cut.state(), &record);

    // Assert: the pin that read the file whole holds its write to it; the
    // one that read it cut short holds no content of it.
    assert_eq!(read_whole, b"0123456789");
    assert_eq!(read_cut, b"0123");
    assert!(held_whole);
    assert!(!held_cut);
    assert!(
        matches!(&after_whole, Err(WriteError::Changed { path }) if *path == file),
        "{after_whole:?}"
    );
    after_cut.expect("the write is not conditional on a file that was not read whole");
}

#[test]
fn a_bounded_read_of_the_disk_reads_no_more_than_the_limit() {
    // Arrange
    let (_dir, file, _) = tree_with_a_file();

    // Act
    let reader = inka_core::storage::DiskText;
    let cut = reader.read_up_to(&file, 3).expect("the file reads");
    let whole = reader.read_up_to(&file, 100).expect("the file reads");
    let missing = reader.read_up_to(&file.with_extension("gone"), 3);

    // Assert
    assert_eq!(cut, b"012");
    assert_eq!(whole, b"0123456789");
    assert_eq!(
        missing.expect_err("no such file").kind(),
        io::ErrorKind::NotFound
    );
}

//! The check of the versions of the policy against the history
//! (`docs/en/design/policy-language.md` → Reviewing the policy, the check
//! against the history): a record line a commit adds must not name a
//! version that has been replaced in the commit and in its parent, or, on a
//! part, in the parent; a step whose policy rests on no version that is
//! formal in the parent is a restart, one whose policy has been replaced in
//! the parent puts a replaced version back, and one whose policy is neither
//! the version in force in its first parent nor based on it does not
//! continue from it: each fails that step and no step after it.
//!
//! Each test writes a project as a reviewer would, takes what it holds at
//! each point as a commit, and gives the commits to a storage in memory as
//! its history.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use inka_core::history::{RestsOn, What, check, check_since};
use inka_core::identity::Issuers;
use inka_core::record::Recorded;
use inka_core::record::Timestamp;
use inka_core::record::node::{Frontend, Label};
use inka_core::record::part::{Part, PartFields, PartRecord};
use inka_core::recording::{PartOperation, Replaced};
use inka_core::records;
use inka_core::storage::{Committed, InMemory, Parent, Range, Step, WorkingTree};

mod common;
use common::project::Project;

/// `root` rests on `cell`.
const ARGUMENT: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: cell
}

fiat cell {
    ```
    the cell
    ```
}
";

/// The first version: `carol` is the chief, who accepts every part of the
/// policy, and `alice` the lead, who accepts the fiats.
const FIRST: &str = "\
role chief { carol }
role lead { alice }
phases { draft, pdr }
current draft

accept policy {
    require: role(chief)
}

accept fiat * {
    require: role(lead)
}
";

/// The files of one commit, each by the path the core forms for it.
type Files = BTreeMap<PathBuf, Vec<u8>>;

/// A project with `ARGUMENT`, whose policy `FIRST` is formal as
/// a first version.
fn founded() -> Project {
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write(&project, FIRST);
    project.found_policy("founder");
    project
}

/// The policy without `alice` as the lead: the second version.
fn second() -> String {
    FIRST.replace("{ alice }", "{ bob }")
}

/// Writes the policy file of `project`.
fn write(project: &Project, policy: &str) {
    fs::write(project.dir.path().join("project.inkapolicy"), policy).expect("the policy writes");
}

/// The hash of the version of the policy in the file.
fn version(project: &Project) -> String {
    let policy = project.argument().policy_canonical.expect("a policy");
    policy.version.to_string()
}

/// What `project` holds now of what the check reads, as a commit holds it:
/// the manifest, the policy file, and everything under `records/`.
fn commit(project: &Project) -> Files {
    fn below(directory: &Path, files: &mut Files) {
        for entry in fs::read_dir(directory).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                below(&path, files);
            } else {
                let content = fs::read(&path).expect("the file reads");
                files.insert(path, content);
            }
        }
    }
    let root = project.dir.path();
    let mut files = Files::new();
    for name in ["inka.toml", "project.inkapolicy"] {
        if let Ok(content) = fs::read(root.join(name)) {
            files.insert(root.join(name), content);
        }
    }
    if project.store().is_dir() {
        below(&project.store(), &mut files);
    }
    files
}

/// What `branch` holds now, as a commit of the repository of `project`:
/// by the paths of `project`.
fn commit_as_in(branch: &Project, project: &Project) -> Files {
    commit(branch)
        .into_iter()
        .map(|(path, content)| {
            let below = path.strip_prefix(branch.dir.path()).expect("in the branch");
            (project.dir.path().join(below), content)
        })
        .collect()
}

/// One commit as the history gives it: its files, and the paths it holds
/// as symbolic links and as submodules.
#[derive(Clone, Default)]
struct Snapshot {
    files: Files,
    links: BTreeSet<PathBuf>,
    submodules: BTreeSet<PathBuf>,
}

impl Snapshot {
    /// A commit that holds `files` and no symbolic link.
    fn of(files: &Files) -> Self {
        Self {
            files: files.clone(),
            links: BTreeSet::new(),
            submodules: BTreeSet::new(),
        }
    }

    /// The commit without the file at `path`.
    fn and_without(mut self, path: &Path) -> Self {
        self.files.remove(path);
        self
    }

    /// The commit with a manifest that names `file` as the policy file:
    /// the first file of it named `inka.toml` is its manifest.
    fn and_naming(mut self, file: &str) -> Self {
        let manifest = (self.files.keys())
            .find(|path| path.ends_with("inka.toml"))
            .expect("a manifest")
            .clone();
        self.files
            .insert(manifest, manifest_naming(file).into_bytes());
        self
    }
}

fn parent(id: &str, commit: &Snapshot) -> Parent {
    Parent {
        id: id.to_owned(),
        full_id: String::new(),
        files: commit.files.clone(),
        links: commit.links.clone(),
        submodules: commit.submodules.clone(),
    }
}

/// What `inka eval` reports of the commit `head`, whose parents are
/// `parents`, with a working tree that holds what `head` holds.
fn one_step(project: &Project, head: &Files, parents: &[(&str, &Files)]) -> Vec<String> {
    let parents: Vec<(&str, Snapshot)> = parents
        .iter()
        .map(|(id, files)| (*id, Snapshot::of(files)))
        .collect();
    let parents: Vec<(&str, &Snapshot)> = parents.iter().map(|(id, held)| (*id, held)).collect();
    one_step_of(project, &Snapshot::of(head), &parents)
}

/// [`one_step`] for commits that hold symbolic links as well.
fn one_step_of(project: &Project, head: &Snapshot, parents: &[(&str, &Snapshot)]) -> Vec<String> {
    let storage = InMemory::new();
    for (path, content) in &head.files {
        storage.put(path.clone(), content.clone());
    }
    storage.set_history(Ok(Committed {
        id: String::new(),
        full_id: String::new(),
        head: head.files.clone(),
        links: head.links.clone(),
        submodules: head.submodules.clone(),
        parents: parents
            .iter()
            .map(|(id, commit)| parent(id, commit))
            .collect(),
    }));
    check(project.dir.path(), &storage, Issuers::shipped())
        .expect("the history is read")
        .iter()
        .map(|missing| said(project, &missing.to_string()))
        .collect()
}

/// What `inka eval --since` reports of the commits `steps`, each with its
/// id and the ids of its parents, among `commits`.
fn over(project: &Project, commits: &[(&str, &Files)], steps: &[(&str, &[&str])]) -> Vec<String> {
    let commits: Vec<(&str, Snapshot)> = commits
        .iter()
        .map(|(id, files)| (*id, Snapshot::of(files)))
        .collect();
    let commits: Vec<(&str, &Snapshot)> = commits.iter().map(|(id, held)| (*id, held)).collect();
    over_of(project, &commits, steps)
}

/// [`over`] for commits that hold symbolic links as well.
fn over_of(
    project: &Project,
    commits: &[(&str, &Snapshot)],
    steps: &[(&str, &[&str])],
) -> Vec<String> {
    let held = |id: &str| {
        commits
            .iter()
            .find(|(other, _)| *other == id)
            .unwrap_or_else(|| panic!("no commit {id}"))
            .1
    };
    let (last, _) = steps.last().expect("a step");
    let storage = InMemory::new();
    storage.set_history(Ok(Committed {
        id: (*last).to_owned(),
        head: held(last).files.clone(),
        links: held(last).links.clone(),
        submodules: held(last).submodules.clone(),
        ..Committed::default()
    }));
    storage.set_range(Ok(Range {
        since: "0000000".to_owned(),
        head: (*last).to_owned(),
        steps: steps
            .iter()
            .map(|(id, parents)| Step {
                id: (*id).to_owned(),
                committed: Committed {
                    id: (*id).to_owned(),
                    full_id: String::new(),
                    head: held(id).files.clone(),
                    links: held(id).links.clone(),
                    submodules: held(id).submodules.clone(),
                    parents: parents.iter().map(|id| parent(id, held(id))).collect(),
                },
            })
            .collect(),
    }));
    check_since(project.dir.path(), &storage, Issuers::shipped(), "base")
        .expect("the range is read")
        .removed
        .iter()
        .map(|removed| said(project, &removed.to_string()))
        .collect()
}

/// A finding with the paths from the project directory, written with `/`.
fn said(project: &Project, finding: &str) -> String {
    finding
        .replace(&format!("{}", project.dir.path().display()), "")
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_owned()
}

/// The hash of the version `FIRST`, read in a project that is at another
/// version by writing the file and putting it back.
fn first_version(project: &Project) -> String {
    let path = project.dir.path().join("project.inkapolicy");
    let now = fs::read_to_string(path).expect("a policy");
    write(project, FIRST);
    let first = version(project);
    write(project, &now);
    first
}

/// What is said of the commit `commit` whose policy does not continue from
/// the version in force in its first parent, named `first`.
fn not_continued(commit: &str, first: &str) -> String {
    format!(
        "project.inkapolicy: the version of the policy in {commit} is not the one in force in \
         {first}, nor based on it: the change must be accepted under the version in force"
    )
}

/// Makes the second version formal: the chief accepts the one changed part.
fn replace_the_first(project: &mut Project) {
    let first = project.policy_version();
    write(project, &second());
    project.accept_part("carol", "role:lead", Replaced::Version(first));
    assert_eq!(project.evaluate().policy_not_formal, None);
}

/// `alice` accepts `cell` in a record that names the version `policy`,
/// which is not the one in the file: the file is put back afterwards, as
/// someone who has left a role would write a record under the version in
/// which they still held it.
fn accept_under(project: &mut Project, policy: &str) {
    let now = fs::read_to_string(project.dir.path().join("project.inkapolicy")).expect("a policy");
    write(project, policy);
    project.accept("alice", "cell");
    write(project, &now);
}

/// A judgement `label` of `reviewer` on the role `lead` of the second
/// version that names the version `names`, written past the rules of
/// recording.
fn judge_naming(project: &Project, reviewer: &str, label: Label, names: &str) {
    let (of, part) = (&second(), &Part::Role("lead".to_owned()));
    let mut map = inka_core::source::SourceMap::new();
    let file = map.add_file("p.inkapolicy".into(), of.clone());
    let parsed = inka_core::policy::parse(file, of);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let canonical = inka_core::policy::canonical::canonical(&parsed.policy);
    let name = part.to_string();
    let view_hash = canonical
        .parts
        .iter()
        .find(|found| found.name == name)
        .expect("the part")
        .hash;
    let timestamp: Timestamp = "2026-12-07T23:00:00Z".parse().expect("a timestamp");
    let record = PartRecord::new(PartFields {
        part: part.clone(),
        view_hash,
        label,
        comment: None,
        re: None,
        reviewer: reviewer.to_owned(),
        timestamp,
        phase: Some("draft".to_owned()),
        until: None,
        policy_hash: Some(names.to_owned()),
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record");
    records::record_on_parts(
        &WorkingTree::new(project.dir.path()),
        &project.store(),
        (canonical.version, &canonical.text),
        &[record],
    )
    .expect("the record is written");
}

#[test]
fn a_record_that_names_the_version_before_its_reviewer_left_a_role_fails_the_step_that_adds_it() {
    // Arrange: alice was the lead in the first version, and is not in the
    // second, which is formal. She then writes an acceptance that names
    // the first.
    let mut project = founded();
    let first = commit(&project);
    replace_the_first(&mut project);
    let replaced = commit(&project);
    accept_under(&mut project, FIRST);
    let added = commit(&project);

    // Act
    let by_eval = one_step(&project, &added, &[("bbbbbbb", &replaced)]);
    let since = over(
        &project,
        &[
            ("aaaaaaa", &first),
            ("bbbbbbb", &replaced),
            ("ccccccc", &added),
        ],
        &[("bbbbbbb", &["aaaaaaa"]), ("ccccccc", &["bbbbbbb"])],
    );

    // Assert: the line is named with its file, its number and the commit,
    // and the step that replaced the policy is not.
    assert_eq!(
        by_eval,
        [
            "records/alice.jsonl: line 1, which HEAD adds, names a version of the policy that \
             has been replaced in HEAD and in a parent commit of HEAD: a record names the \
             version it is written under"
        ]
    );
    assert_eq!(
        since,
        [
            "records/alice.jsonl: line 1, which commit ccccccc adds, names a version of the \
             policy that has been replaced in commit ccccccc and in its parent commit bbbbbbb: \
             a record names the version it is written under"
        ]
    );
}

#[test]
fn a_record_under_the_version_in_the_file_holds_and_so_does_the_old_line_in_later_steps() {
    // Arrange: alice accepts under the first version while it is the one
    // in the file; the policy is replaced; bob, the lead now, accepts
    // under the second.
    let mut project = founded();
    let first = commit(&project);
    project.accept("alice", "cell");
    let under_the_first = commit(&project);
    replace_the_first(&mut project);
    let replaced = commit(&project);
    project.accept("bob", "cell");
    let under_the_second = commit(&project);

    // Act
    let since = over(
        &project,
        &[
            ("aaaaaaa", &first),
            ("bbbbbbb", &under_the_first),
            ("ccccccc", &replaced),
            ("ddddddd", &under_the_second),
        ],
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["bbbbbbb"]),
            ("ddddddd", &["ccccccc"]),
        ],
    );
    let by_eval = one_step(&project, &under_the_second, &[("ccccccc", &replaced)]);

    // Assert: alice's line names an old version in every later commit, and
    // no commit adds it there.
    assert_eq!(since, [] as [&str; 0]);
    assert_eq!(by_eval, [] as [&str; 0]);
}

#[test]
fn a_step_that_replaces_the_policy_and_adds_records_under_the_version_of_its_parent_holds() {
    // Arrange: one step, as a squashed pull request is — alice accepts
    // under the first version, then the second replaces it, by acceptances
    // that name the first.
    let mut project = founded();
    let first = commit(&project);
    project.accept("alice", "cell");
    replace_the_first(&mut project);
    let squashed = commit(&project);

    // Act
    let by_eval = one_step(&project, &squashed, &[("aaaaaaa", &first)]);

    // Assert: a replacement of P by Q passes, since its acceptances name
    // P, and so does a record on a node that names the policy of the
    // parent.
    assert_eq!(by_eval, [] as [&str; 0]);
}

#[test]
fn an_acceptance_of_a_part_that_names_a_version_that_was_replaced_in_the_parent_fails() {
    // Arrange: the second version is formal. A further acceptance of its
    // changed part then names the first version, as the acceptances that
    // made it formal did when they were written.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    let first = first_version(&project);
    judge_naming(&project, "erin", Label::Accept, &first);
    let added = commit(&project);

    // Act
    let by_eval = one_step(&project, &added, &[("bbbbbbb", &replaced)]);

    // Assert
    assert_eq!(
        by_eval,
        [
            "records/erin.jsonl: line 1, which HEAD adds, is on a part of the policy and names \
             a version that has been replaced in a parent commit of HEAD"
        ]
    );
}

#[test]
fn taking_an_acceptance_back_in_the_same_step_does_not_make_the_old_version_a_new_one() {
    // Arrange: the second version is formal by the chief's acceptance of
    // its changed part. One step then has the chief's abstain on that part,
    // naming the first version as the acceptance did: with it the second
    // version is not formal in the commit, and has replaced nothing there.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    let first = first_version(&project);
    judge_naming(&project, "carol", Label::Abstain, &first);
    assert!(project.evaluate().policy_not_formal.is_some());
    let added = commit(&project);

    // Act
    let by_eval = one_step(&project, &added, &[("bbbbbbb", &replaced)]);

    // Assert: what replaced what is read in the parent as well, where the
    // second version did replace the first.
    assert_eq!(
        by_eval,
        [
            "records/carol.jsonl: line 2, which HEAD adds, is on a part of the policy and names \
             a version that has been replaced in a parent commit of HEAD"
        ]
    );
}

#[test]
fn a_record_on_a_part_of_a_version_that_is_formal_names_that_version_and_holds() {
    // Arrange: the second version is formal in the parent. A hold on one
    // of its parts, and an acceptance of another, name the second version
    // itself.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    let hold = project
        .apply_on_part(
            "erin",
            PartOperation::Hold {
                part: "role:lead".to_owned(),
                comment: Some("not yet".to_owned()),
            },
            Replaced::Version(project.policy_version()),
        )
        .expect("the hold is recorded");
    let accept = project.accept_part(
        "erin",
        "phases",
        Replaced::Version(project.policy_version()),
    );
    let added = commit(&project);

    // Act
    let by_eval = one_step(&project, &added, &[("bbbbbbb", &replaced)]);

    // Assert
    let second = version(&project);
    assert_eq!(hold.policy_hash(), Some(second.as_str()));
    assert_eq!(accept.policy_hash(), Some(second.as_str()));
    assert_eq!(by_eval, [] as [&str; 0]);
}

#[test]
fn a_merge_of_a_branch_that_replaced_the_policy_and_one_that_recorded_under_the_old_holds() {
    // Arrange: two branches part at the first version. On one the second
    // version becomes formal; on the other alice, still the lead there,
    // accepts under the first. The merge has the policy file of the first
    // branch and the records of both.
    let mut ours = founded();
    let base = commit(&ours);
    let mut theirs = ours.fork();
    replace_the_first(&mut ours);
    let replaced = commit(&ours);
    theirs.accept("alice", "cell");
    let recorded = commit_as_in(&theirs, &ours);
    ours.merge(&theirs);
    let merged = commit(&ours);

    // Act
    let commits = [
        ("aaaaaaa", &base),
        ("bbbbbbb", &replaced),
        ("ccccccc", &recorded),
        ("ddddddd", &merged),
    ];
    let since = over(
        &ours,
        &commits,
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["aaaaaaa"]),
            ("ddddddd", &["bbbbbbb", "ccccccc"]),
        ],
    );
    let by_eval = one_step(
        &ours,
        &merged,
        &[("bbbbbbb", &replaced), ("ccccccc", &recorded)],
    );
    let rebased = one_step(&ours, &merged, &[("bbbbbbb", &replaced)]);

    // Assert: the merge adds no line, since each is in a parent of it. The
    // same content as one step on the first branch alone does add alice's
    // line, after the version it names was replaced.
    assert_eq!(since, [] as [&str; 0]);
    assert_eq!(by_eval, [] as [&str; 0]);
    assert_eq!(rebased.len(), 1, "{rebased:?}");
    assert!(rebased[0].starts_with("records/alice.jsonl: line 1, which HEAD adds"));
}

/// Accepts the part `part` of the policy in the file for `dave` under no
/// policy: an acceptance of a restart.
fn accept_again(project: &mut Project, part: &str) {
    project
        .apply_on_part(
            "dave",
            PartOperation::Accept {
                part: part.to_owned(),
                comment: None,
            },
            Replaced::None,
        )
        .expect("the acceptance of a restart is recorded");
}

#[test]
fn a_restart_fails_the_step_that_makes_it_and_no_step_after_it() {
    // Arrange: the chief has left; the policy in the file names a new
    // chief and a new lead, and its changed parts are accepted under no
    // policy. Then bob, the lead of the restarted policy, accepts `cell`.
    let mut project = founded();
    let first = commit(&project);
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    let proposed = commit(&project);
    accept_again(&mut project, "role:chief");
    let half_way = commit(&project);
    accept_again(&mut project, "role:lead");
    assert_eq!(project.evaluate().policy_not_formal, None);
    let restarted = commit(&project);
    project.accept("bob", "cell");
    let after = commit(&project);
    accept_under(&mut project, FIRST);
    let late = commit(&project);

    // Act
    let commits = [
        ("aaaaaaa", &first),
        ("bbbbbbb", &proposed),
        ("ccccccc", &half_way),
        ("ddddddd", &restarted),
        ("eeeeeee", &after),
    ];
    let since = over(
        &project,
        &commits,
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["bbbbbbb"]),
            ("ddddddd", &["ccccccc"]),
            ("eeeeeee", &["ddddddd"]),
        ],
    );
    let at_the_restart = one_step(&project, &restarted, &[("ccccccc", &half_way)]);
    let after_it = one_step(&project, &after, &[("ddddddd", &restarted)]);
    let squashed = one_step(&project, &restarted, &[("aaaaaaa", &first)]);
    let under_the_old = one_step(&project, &late, &[("eeeeeee", &after)]);

    // Assert: the step with which the policy becomes formal again, and no
    // other; a policy that is proposed and not formal yet is no restart.
    let restart = |commit: &str, parents: &str| {
        format!(
            "project.inkapolicy: the policy of {commit} is formal and rests on no version that \
             is formal in {parents}: it is a restart of the policy, which fails the check of the \
             step that makes it"
        )
    };
    assert_eq!(
        since,
        [restart("commit ddddddd", "its parent commit ccccccc")]
    );
    assert_eq!(at_the_restart, [restart("HEAD", "a parent commit of HEAD")]);
    assert_eq!(after_it, [] as [&str; 0]);
    assert_eq!(squashed, [restart("HEAD", "a parent commit of HEAD")]);
    // A record added after the restart that names the version that was
    // formal before it names a version the restart left behind: alice
    // was the lead there.
    assert_eq!(
        under_the_old,
        [
            "records/alice.jsonl: line 1, which HEAD adds, names a version of the policy that \
             has been replaced in HEAD and in a parent commit of HEAD: a record names the \
             version it is written under"
        ]
    );
}

#[test]
fn a_merge_of_two_branches_that_each_replaced_the_same_version_holds_with_the_policy_of_one() {
    // Arrange: two branches part at the first version, and each makes a
    // version of its own formal. The merge keeps the policy file of the
    // first branch, and has the records and the stored versions of both.
    let mut ours = founded();
    let base = commit(&ours);
    let mut theirs = ours.fork();
    replace_the_first(&mut ours);
    let one = commit(&ours);
    let first = theirs.policy_version();
    write(&theirs, &FIRST.replace("{ alice }", "{ erin }"));
    theirs.accept_part("carol", "role:lead", Replaced::Version(first));
    assert_eq!(theirs.evaluate().policy_not_formal, None);
    let other = commit_as_in(&theirs, &ours);
    ours.merge(&theirs);
    let merged = commit(&ours);
    ours.accept("bob", "cell");
    let after = commit(&ours);

    // Act
    let since = over(
        &ours,
        &[
            ("aaaaaaa", &base),
            ("bbbbbbb", &one),
            ("ccccccc", &other),
            ("ddddddd", &merged),
            ("eeeeeee", &after),
        ],
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["aaaaaaa"]),
            ("ddddddd", &["bbbbbbb", "ccccccc"]),
            ("eeeeeee", &["ddddddd"]),
        ],
    );

    // Assert: the policy of the merge is the formal version of one parent,
    // and has not been replaced in the other, whose version does not rest
    // on it.
    assert_eq!(since, [] as [&str; 0]);
}

#[test]
fn a_merge_with_an_old_commit_does_not_let_through_what_the_other_parent_fails() {
    // Arrange: the second version is formal. Two merges have the commit
    // of the first version as their second parent: one adds a record of
    // alice that names the first version, the other puts the first version
    // back in the policy file.
    let mut project = founded();
    let first = commit(&project);
    replace_the_first(&mut project);
    let replaced = commit(&project);
    accept_under(&mut project, FIRST);
    let with_a_line = commit(&project);
    let mut put_back = replaced.clone();
    put_back.insert(
        project.dir.path().join("project.inkapolicy"),
        FIRST.as_bytes().to_vec(),
    );
    let parents = [("bbbbbbb", &replaced), ("aaaaaaa", &first)];

    // Act
    let line = one_step(&project, &with_a_line, &parents);
    let policy = one_step(&project, &put_back, &parents);
    let commits = [
        ("aaaaaaa", &first),
        ("bbbbbbb", &replaced),
        ("ccccccc", &with_a_line),
    ];
    let since = over(
        &project,
        &commits,
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["bbbbbbb", "aaaaaaa"]),
        ],
    );

    // Assert: one parent is enough to fail the line, and the policy of a
    // merge has been replaced in no parent.
    assert_eq!(line.len(), 1, "{line:?}");
    assert!(line[0].starts_with("records/alice.jsonl: line 1, which HEAD adds, names a version"));
    assert_eq!(
        since,
        [
            "records/alice.jsonl: line 1, which commit ccccccc adds, names a version of the \
             policy that has been replaced in commit ccccccc and in one of its parent commits \
             bbbbbbb, aaaaaaa: a record names the version it is written under"
        ]
    );
    assert_eq!(policy.len(), 1, "{policy:?}");
    assert!(
        policy[0].starts_with(
            "project.inkapolicy: the policy of HEAD is a version that has been replaced in a \
             parent commit of HEAD: it is put back"
        ),
        "{policy:?}"
    );
}

#[test]
fn taking_the_policy_away_fails_the_step_that_does_it_and_no_step_after_it() {
    // Arrange: a formal policy; a commit whose manifest names no policy;
    // and a commit after it.
    let project = founded();
    let founded = commit(&project);
    let manifest = project.dir.path().join("inka.toml");
    let with = |text: &str| {
        let mut files = founded.clone();
        files.insert(manifest.clone(), text.as_bytes().to_vec());
        files
    };
    let unnamed = with("[project]\nname = \"t\"\n\n[values]\nfiles = []\n");

    // Act
    let removed = |commit: &Files| {
        (
            one_step(&project, commit, &[("aaaaaaa", &founded)]),
            one_step(&project, commit, &[("bbbbbbb", commit)]),
        )
    };
    let (of_unnamed, after_unnamed) = removed(&unnamed);
    let since = over(
        &project,
        &[
            ("aaaaaaa", &founded),
            ("bbbbbbb", &unnamed),
            ("ccccccc", &unnamed),
        ],
        &[("bbbbbbb", &["aaaaaaa"]), ("ccccccc", &["bbbbbbb"])],
    );

    // Assert
    let said = "inka.toml: HEAD has no policy, and a version of the policy was formal in a \
                parent commit of HEAD: the policy is removed, which fails the check of the step \
                that does it";
    assert_eq!(of_unnamed, [said]);
    assert_eq!(after_unnamed, [] as [&str; 0]);
    assert_eq!(
        since,
        [
            "inka.toml: commit bbbbbbb has no policy, and a version of the policy was formal in \
             its parent commit aaaaaaa: the policy is removed, which fails the check of the step \
             that does it"
        ]
    );
}

#[test]
fn a_first_version_is_no_restart() {
    // Arrange: a parent with the policy and no acceptance, and a commit in
    // which every part is accepted under no policy; and the same in one
    // commit without a parent.
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write(&project, FIRST);
    let proposed = commit(&project);
    project.found_policy("founder");
    let founded = commit(&project);

    // Act
    let with_a_parent = one_step(&project, &founded, &[("aaaaaaa", &proposed)]);
    let without = one_step(&project, &founded, &[]);

    // Assert
    assert_eq!(with_a_parent, [] as [&str; 0]);
    assert_eq!(without, [] as [&str; 0]);
}

#[test]
fn putting_a_replaced_version_back_in_the_file_fails_the_step_that_does_it() {
    // Arrange: the second version is formal, and a commit has the text of
    // the first in the policy file again, with a record of alice under it.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    write(&project, FIRST);
    project.accept("alice", "cell");
    let back = commit(&project);

    // Act
    let by_eval = one_step(&project, &back, &[("bbbbbbb", &replaced)]);

    // Assert: the record names the policy in the file of its commit, and
    // that policy has been replaced in the parent.
    assert_eq!(by_eval.len(), 1, "{by_eval:?}");
    assert!(
        by_eval[0].starts_with(
            "project.inkapolicy: the policy of HEAD is a version that has been replaced in a \
             parent commit of HEAD: it is put back"
        ),
        "{by_eval:?}"
    );
}

#[test]
fn a_stored_version_that_is_removed_or_changed_is_named_as_a_stored_view_is() {
    // Arrange: a commit that lacks a stored version its parent holds, and
    // a working tree in which the one `HEAD` holds is changed.
    let project = founded();
    let founded = commit(&project);
    let stored = founded
        .keys()
        .find(|path| {
            path.extension().is_some_and(|ext| ext == "inkapolicy")
                && path.starts_with(project.store())
        })
        .expect("a stored version")
        .clone();
    let mut without = founded.clone();
    without.remove(&stored);
    let name = said(&project, &stored.display().to_string());

    // Act
    let since = over(
        &project,
        &[("aaaaaaa", &founded), ("bbbbbbb", &without)],
        &[("bbbbbbb", &["aaaaaaa"])],
    );
    let storage = InMemory::new();
    for (path, content) in &founded {
        storage.put(path.clone(), content.clone());
    }
    storage.put(stored.clone(), "role chief { mallory }\n");
    storage.set_history(Ok(Committed {
        head: founded.clone(),
        ..Committed::default()
    }));
    let by_eval: Vec<String> = check(project.dir.path(), &storage, Issuers::shipped())
        .expect("the history is read")
        .iter()
        .map(|missing| said(&project, &missing.to_string()))
        .collect();

    // Assert
    assert_eq!(
        since,
        [format!(
            "{name}: the stored version of the policy of parent commit aaaaaaa is removed or \
             changed in commit bbbbbbb"
        )]
    );
    assert_eq!(
        by_eval,
        [format!(
            "{name}: the stored version of the policy of HEAD is removed or changed in the \
             working tree"
        )]
    );
}

#[test]
fn a_commit_whose_records_do_not_read_says_that_its_versions_were_not_checked() {
    // Arrange: a commit that adds a line that is no record.
    let project = founded();
    let founded = commit(&project);
    let mut broken = founded.clone();
    broken.insert(project.store().join("mallory.jsonl"), b"{}\n".to_vec());

    // Act
    let since = over(
        &project,
        &[("aaaaaaa", &founded), ("bbbbbbb", &broken)],
        &[("bbbbbbb", &["aaaaaaa"])],
    );
    let by_eval = one_step(&project, &broken, &[("aaaaaaa", &founded)]);

    // Assert: a range says so, and so does the check of one step, of
    // `HEAD`: it does not leave it to the evaluation that follows, which
    // reads the working tree and not the commit.
    assert_eq!(
        since,
        [
            "records: the records of commit bbbbbbb cannot be read, so the versions of the \
             policy they name were not checked against the history"
        ]
    );
    assert_eq!(
        by_eval,
        [
            "records: the records of HEAD cannot be read, so the versions of the policy they \
             name were not checked against the history"
        ]
    );
}

#[test]
fn record_lines_and_stored_versions_that_do_not_read_are_each_said_and_the_versions_of_head_too() {
    // Arrange: a commit that adds a line that is no record, in a file
    // that is read before the stored versions, and changes a stored
    // version, which no longer hashes to its name.
    let project = founded();
    let founded = commit(&project);
    let stored = (founded.keys())
        .find(|path| path.starts_with(project.store().join("policies")))
        .expect("a stored version")
        .clone();
    let mut broken = founded.clone();
    broken.insert(project.store().join("mallory.jsonl"), b"{}\n".to_vec());
    broken.insert(stored, second().into_bytes());

    // Act
    let since = of_the_versions(over(
        &project,
        &[("aaaaaaa", &founded), ("bbbbbbb", &broken)],
        &[("bbbbbbb", &["aaaaaaa"])],
    ));
    let by_eval = of_the_versions(one_step(&project, &broken, &[("aaaaaaa", &founded)]));

    // Assert: a range says both, and so does the check of one step.
    assert_eq!(
        since,
        [
            "records: the records of commit bbbbbbb cannot be read, so the versions of the \
             policy they name were not checked against the history",
            "records/policies: the stored versions of the policy of commit bbbbbbb cannot be \
             read, so the versions of the policy were not checked against the history",
        ]
    );
    assert_eq!(
        by_eval,
        [
            "records: the records of HEAD cannot be read, so the versions of the policy they \
             name were not checked against the history",
            "records/policies: the stored versions of the policy of HEAD cannot be read, so \
             the versions of the policy were not checked against the history",
        ]
    );
}

/// `hash`, a version as a record spells it, with its hex digits in
/// uppercase: another spelling of the same digest.
fn in_uppercase(hash: &str) -> String {
    let hex = hash.strip_prefix("sha256:").expect("a sha256 digest");
    format!("sha256:{}", hex.to_uppercase())
}

#[test]
fn a_version_is_the_same_replaced_version_whichever_case_its_hex_digits_are_written_in() {
    // Arrange: the second version is formal. One step adds a record on a
    // node and one on a part that name the first version, each spelled
    // once in lowercase and once in uppercase.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    let first = first_version(&project);
    let upper = in_uppercase(&first);
    assert_ne!(first, upper);
    accept_under(&mut project, FIRST);
    judge_naming(&project, "erin", Label::Accept, &first);
    let lower = commit(&project);
    let spelled_in_uppercase: Files = lower
        .iter()
        .map(|(path, content)| {
            let is_added = ["alice.jsonl", "erin.jsonl"]
                .iter()
                .any(|name| path.ends_with(name));
            let content = if is_added {
                let text = String::from_utf8(content.clone()).expect("a record file");
                assert!(text.contains(&first), "{text}");
                text.replace(&first, &upper).into_bytes()
            } else {
                content.clone()
            };
            (path.clone(), content)
        })
        .collect();

    // Act
    let of_lower = one_step(&project, &lower, &[("bbbbbbb", &replaced)]);
    let of_upper = one_step(&project, &spelled_in_uppercase, &[("bbbbbbb", &replaced)]);

    // Assert: both lines, under either spelling.
    let found = [
        "records/alice.jsonl: line 1, which HEAD adds, names a version of the policy that has \
         been replaced in HEAD and in a parent commit of HEAD: a record names the version it \
         is written under",
        "records/erin.jsonl: line 1, which HEAD adds, is on a part of the policy and names a \
         version that has been replaced in a parent commit of HEAD",
    ];
    assert_eq!(of_lower, found);
    assert_eq!(of_upper, found);
}

/// The manifest of `founded`, with `file` as the policy file it names.
fn manifest_naming(file: &str) -> String {
    format!(
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"{file}\"\n"
    )
}

#[test]
fn a_policy_named_through_a_parent_directory_inside_the_project_is_checked_as_any_other() {
    // Arrange: commits whose manifest names the policy file by a path that
    // steps into a directory and back. A project is not loaded with such
    // a manifest, and a commit that holds one is read as it was written:
    // the path leads to the file itself. The policy is then restarted.
    let mut project = founded();
    let through_a_parent = |files: Files| -> Files {
        let named = Snapshot::of(&files).and_naming("sub/../project.inkapolicy");
        named.files
    };
    assert_eq!(project.evaluate().policy_not_formal, None);
    let first = through_a_parent(commit(&project));
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    accept_again(&mut project, "role:chief");
    accept_again(&mut project, "role:lead");
    assert_eq!(project.evaluate().policy_not_formal, None);
    let restarted = through_a_parent(commit(&project));

    // Act
    let by_eval = one_step(&project, &restarted, &[("aaaaaaa", &first)]);
    let since = over(
        &project,
        &[("aaaaaaa", &first), ("bbbbbbb", &restarted)],
        &[("bbbbbbb", &["aaaaaaa"])],
    );

    // Assert: the restart is found, and named with the file.
    assert_eq!(
        by_eval,
        [
            "project.inkapolicy: the policy of HEAD is formal and rests on no version that is \
             formal in a parent commit of HEAD: it is a restart of the policy, which fails the \
             check of the step that makes it"
        ]
    );
    assert_eq!(
        since,
        [
            "project.inkapolicy: the policy of commit bbbbbbb is formal and rests on no version \
             that is formal in its parent commit aaaaaaa: it is a restart of the policy, which \
             fails the check of the step that makes it"
        ]
    );
}

#[test]
fn a_policy_file_a_commit_names_and_cannot_supply_is_said_not_to_be_checked() {
    // Arrange: a formal policy; then a commit whose manifest names a
    // policy file outside the project, and one whose manifest names a file
    // the commit does not hold. Neither is a commit without a policy.
    let project = founded();
    let founded = commit(&project);
    let naming = |file: &str| {
        let mut files = founded.clone();
        files.insert(
            project.dir.path().join("inka.toml"),
            manifest_naming(file).into_bytes(),
        );
        files
    };
    let outside = naming("../outside.inkapolicy");
    let not_held = naming("gone.inkapolicy");

    // Act
    let of_outside = one_step(&project, &outside, &[("aaaaaaa", &founded)]);
    let of_not_held = one_step(&project, &not_held, &[("aaaaaaa", &founded)]);
    let after = one_step(&project, &founded, &[("bbbbbbb", &outside)]);
    let both = one_step(&project, &outside, &[("bbbbbbb", &outside)]);
    let since = over(
        &project,
        &[
            ("aaaaaaa", &founded),
            ("bbbbbbb", &outside),
            ("ccccccc", &founded),
        ],
        &[("bbbbbbb", &["aaaaaaa"]), ("ccccccc", &["bbbbbbb"])],
    );

    // Assert: the step is said not to be checked, once, with the commit
    // that cannot supply its policy; it is not passed over as a commit
    // without a policy is, and nothing is read in the place of the file.
    let of_head = "inka.toml: the policy file the manifest of HEAD names cannot be read from \
                   that commit, so the versions of the policy were not checked against the \
                   history";
    assert_eq!(of_outside, [of_head]);
    assert_eq!(of_not_held, [of_head]);
    assert_eq!(both, [of_head]);
    assert_eq!(
        after,
        [
            "inka.toml: the policy file the manifest of a parent commit of HEAD names cannot be \
             read from that commit, so the versions of the policy of HEAD were not checked \
             against the history"
        ]
    );
    assert_eq!(
        since,
        [
            "inka.toml: the policy file the manifest of commit bbbbbbb names cannot be read \
             from that commit, so the versions of the policy were not checked against the \
             history",
            "inka.toml: the policy file the manifest of its parent commit bbbbbbb names cannot \
             be read from that commit, so the versions of the policy of commit ccccccc were \
             not checked against the history",
        ]
    );
}

/// A signed acceptance by `reviewer` of the role `lead` of `FIRST`, as a
/// record line, and a copy of it with the signature of another record: the
/// same record by its id, which covers neither `sig` nor `cert`, and one
/// that does not verify.
fn signed_with_a_copy_that_does_not_verify(reviewer: &str) -> (String, String) {
    let mut map = inka_core::source::SourceMap::new();
    let file = map.add_file("p.inkapolicy".into(), FIRST.to_owned());
    let parsed = inka_core::policy::parse(file, FIRST);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let canonical = inka_core::policy::canonical::canonical(&parsed.policy);
    let part = Part::Role("lead".to_owned());
    let name = part.to_string();
    let view_hash = (canonical.parts.iter())
        .find(|found| found.name == name)
        .expect("the part")
        .hash;
    let at = |timestamp: &str| {
        let fields = PartFields {
            part: part.clone(),
            view_hash,
            label: Label::Accept,
            comment: None,
            re: None,
            reviewer: reviewer.to_owned(),
            timestamp: timestamp.parse().expect("a timestamp"),
            phase: Some("draft".to_owned()),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        };
        inka_core::identity::test_issuer::signed(fields, "1001", 3)
    };
    let (signed, other) = (at("2026-12-07T23:00:00Z"), at("2026-12-07T23:00:01Z"));
    let line = serde_json::to_string(&signed).expect("a record line");
    let mut copy: serde_json::Value = serde_json::from_str(&line).expect("a JSON object");
    copy["sig"] = other
        .signature()
        .expect("a signed record")
        .sig
        .clone()
        .into();
    let copy = copy.to_string();
    // The two lines are one record, and only the first verifies.
    let read = |line: &str| match Recorded::from_line(line).expect("a record line") {
        Recorded::Part(record) => record,
        Recorded::Node(_) => panic!("a record on a part"),
    };
    assert_eq!(read(&copy).id(), signed.id());
    assert!(read(&line).verified(Issuers::shipped()).is_ok());
    assert!(read(&copy).verified(Issuers::shipped()).is_err());
    (line, copy)
}

/// What the check of the versions makes of one state of a step.
#[derive(Clone, Copy, Debug)]
enum Is {
    /// Everything is read, and the state has its policy.
    Read,
    /// The state names no policy, a fact the commit gives whole: the step
    /// is checked.
    NoPolicy,
    /// The manifest of the state is not read.
    ManifestNotRead,
    /// The policy file the manifest names is not read.
    PolicyNotRead,
    /// The record lines of the state are not read, or it holds a symbolic
    /// link where a record file or a stored version goes.
    RecordsNotRead,
    /// The stored versions of the state are not read.
    VersionsNotRead,
}

/// What is said of a step of the commit `commit` whose state that `is` so
/// is the commit itself, or a parent of it named `parents`: the lines of
/// the check of the versions, in a check of one step (`by_eval`) or of a
/// range.
fn expected(is: Is, of_a_parent: bool, by_eval: bool) -> Vec<String> {
    let (commit, parents) = if by_eval {
        ("HEAD", "a parent commit of HEAD")
    } else {
        ("commit bbbbbbb", "its parent commit aaaaaaa")
    };
    let not_checked = "not checked against the history";
    let line = match (is, of_a_parent) {
        (Is::Read, _) | (Is::NoPolicy, true) => return Vec::new(),
        (Is::NoPolicy, false) => format!(
            "inka.toml: {commit} has no policy, and a version of the policy was formal in \
             {parents}: the policy is removed, which fails the check of the step that does it"
        ),
        (Is::ManifestNotRead, false) => format!(
            "inka.toml: the manifest of {commit} cannot be read from that commit, so the \
             versions of the policy were {not_checked}"
        ),
        (Is::ManifestNotRead, true) => format!(
            "inka.toml: the manifest of {parents} cannot be read from that commit, so the \
             versions of the policy of {commit} were {not_checked}"
        ),
        (Is::PolicyNotRead, false) => format!(
            "inka.toml: the policy file the manifest of {commit} names cannot be read from \
             that commit, so the versions of the policy were {not_checked}"
        ),
        (Is::PolicyNotRead, true) => format!(
            "inka.toml: the policy file the manifest of {parents} names cannot be read from \
             that commit, so the versions of the policy of {commit} were {not_checked}"
        ),
        // Of `HEAD` as of any other commit: the evaluation that follows
        // reads the working tree, and is not relied on to say it.
        (Is::RecordsNotRead, false) => format!(
            "records: the records of {commit} cannot be read, so the versions of the policy \
             they name were {not_checked}"
        ),
        (Is::RecordsNotRead, true) => format!(
            "records: the records of {parents} cannot be read, so the versions of the policy \
             of {commit} were {not_checked}"
        ),
        // Of `HEAD` as of any other commit: the evaluation that follows
        // reads the working tree, and is not relied on to say it.
        (Is::VersionsNotRead, false) => format!(
            "records/policies: the stored versions of the policy of {commit} cannot be read, \
             so the versions of the policy were {not_checked}"
        ),
        (Is::VersionsNotRead, true) => format!(
            "records/policies: the stored versions of the policy of {parents} cannot be read, \
             so the versions of the policy of {commit} were {not_checked}"
        ),
    };
    vec![line]
}

/// The lines of `found` that the check of the versions says: that a step
/// was not checked, or that it breaks a rule. A line of a file that is
/// missing or changed, or of a symbolic link, is of the other check.
fn of_the_versions(found: Vec<String>) -> Vec<String> {
    let said = [
        "not checked against the history",
        "the policy is removed",
        "restart of the policy",
        "it is put back",
        "has been replaced",
        "in force",
    ];
    found
        .into_iter()
        .filter(|line| said.iter().any(|said| line.contains(said)))
        .collect()
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_state_the_check_cannot_read_is_never_taken_for_one_without_a_policy() {
    // Arrange: a commit with a formal policy, and one state for each thing
    // the check of the versions reads of a commit and how it can be there
    // (`docs/en/design/spec.md` → Evaluation semantics, What is read of a
    // commit).
    let project = founded();
    let root = project.dir.path().to_owned();
    let store = project.store();
    let founded = Snapshot::of(&commit(&project));
    let manifest = root.join("inka.toml");
    let policy = root.join("project.inkapolicy");
    let stored = (founded.files.keys())
        .find(|path| path.starts_with(store.join("policies")))
        .expect("a stored version")
        .clone();
    let with = |path: &Path, content: &[u8]| {
        let mut state = founded.clone();
        state.files.insert(path.to_owned(), content.to_vec());
        state
    };
    let without = |path: &Path| {
        let mut state = founded.clone();
        state.files.remove(path);
        state
    };
    let linked = |mut state: Snapshot, path: PathBuf| {
        state.links.insert(path);
        state
    };
    let as_a_submodule = |mut state: Snapshot, path: PathBuf| {
        state.submodules.insert(path);
        state
    };
    let naming = |file: &str| with(&manifest, manifest_naming(file).as_bytes());
    let founded_manifest = manifest_naming("project.inkapolicy");
    // A text that is no policy, stored under the name it hashes to.
    let no_policy = "role {\n";
    let hash = inka_core::policy::canonical::version_hash(no_policy).to_string();
    let hex = hash.rsplit(':').next().expect("a digest");
    let stored_no_policy = store.join("policies").join(format!("{hex}.inkapolicy"));
    // The records of the founder, all on parts, and one of them; and a
    // signed record of the founder on a part, with a copy of it that does
    // not verify.
    let of_the_founder = store.join("founder.jsonl");
    let founding = String::from_utf8(founded.files[&of_the_founder].clone()).expect("record lines");
    let accepted = founding.lines().next().expect("a record on a part");
    let (signed, signed_copy) = signed_with_a_copy_that_does_not_verify("founder");

    let states: Vec<(&str, Is, Snapshot)> = vec![
        // The manifest.
        ("no manifest", Is::NoPolicy, without(&manifest)),
        (
            "a manifest that is a symbolic link",
            Is::ManifestNotRead,
            linked(without(&manifest), manifest.clone()),
        ),
        (
            "a directory where the manifest goes",
            Is::ManifestNotRead,
            with(&manifest.join("inka.toml"), founded_manifest.as_bytes()).and_without(&manifest),
        ),
        (
            "a directory where the manifest goes, with a symbolic link alone below it",
            Is::ManifestNotRead,
            linked(without(&manifest), manifest.join("inka.toml")),
        ),
        (
            "a submodule where the manifest goes",
            Is::ManifestNotRead,
            as_a_submodule(without(&manifest), manifest.clone()),
        ),
        (
            "a manifest that is not UTF-8",
            Is::ManifestNotRead,
            with(&manifest, b"\xff\xfe"),
        ),
        (
            "a manifest that is not TOML",
            Is::ManifestNotRead,
            with(&manifest, b"[project\n"),
        ),
        // A text that does not read as a manifest: whether the commit has
        // a policy is not known.
        (
            "a manifest that is TOML and has no `[project]`",
            Is::ManifestNotRead,
            with(&manifest, b"[later]\nkey = 1\n"),
        ),
        (
            "a manifest with a table this inka does not know",
            Is::ManifestNotRead,
            with(
                &manifest,
                format!("{founded_manifest}\n[later]\nkey = 1\n").as_bytes(),
            ),
        ),
        (
            "a manifest that names another version of inka",
            Is::Read,
            with(
                &manifest,
                founded_manifest
                    .replace("name = \"t\"\n", "name = \"t\"\ninka-version = \"0.0.0\"\n")
                    .as_bytes(),
            ),
        ),
        // The policy file it names.
        (
            "a manifest without `[policy]`",
            Is::NoPolicy,
            with(
                &manifest,
                b"[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
            ),
        ),
        (
            "a path that leaves the project",
            Is::PolicyNotRead,
            naming("../project.inkapolicy"),
        ),
        (
            "a path that leaves the project and comes back",
            Is::PolicyNotRead,
            naming("../here/project.inkapolicy"),
        ),
        ("the project directory", Is::PolicyNotRead, naming("sub/..")),
        (
            "a `..` over a directory of the commit",
            Is::Read,
            with(&root.join("sub/kept"), b"").and_naming("sub/../project.inkapolicy"),
        ),
        (
            "a `..` over a file of the commit",
            Is::PolicyNotRead,
            with(&root.join("blocked"), b"").and_naming("blocked/../project.inkapolicy"),
        ),
        (
            "a `..` over a file below a directory of the commit",
            Is::PolicyNotRead,
            with(&root.join("sub/blocked"), b"").and_naming("sub/blocked/../../project.inkapolicy"),
        ),
        (
            "a `..` over a name the commit does not hold",
            Is::Read,
            naming("absent/../project.inkapolicy"),
        ),
        (
            "a `..` over a symbolic link of the commit",
            Is::PolicyNotRead,
            linked(naming("sub/../project.inkapolicy"), root.join("sub")),
        ),
        (
            "a `..` over a symbolic link below a directory",
            Is::PolicyNotRead,
            linked(
                naming("sub/deep/../../project.inkapolicy"),
                root.join("sub/deep"),
            ),
        ),
        (
            "a `..` over a submodule of the commit",
            Is::PolicyNotRead,
            as_a_submodule(naming("sub/../project.inkapolicy"), root.join("sub")),
        ),
        (
            "a `..` over a name inside a submodule of the commit",
            Is::PolicyNotRead,
            as_a_submodule(
                naming("vendor/child/../../project.inkapolicy"),
                root.join("vendor"),
            ),
        ),
        (
            "a `..` over a name beside a submodule of the commit",
            Is::Read,
            as_a_submodule(
                with(&root.join("sub/kept"), b"").and_naming("sub/../project.inkapolicy"),
                root.join("vendor"),
            ),
        ),
        (
            "a policy file that is a symbolic link",
            Is::PolicyNotRead,
            linked(without(&policy), policy.clone()),
        ),
        ("no file at the path", Is::PolicyNotRead, without(&policy)),
        (
            "a directory at the path",
            Is::PolicyNotRead,
            with(&policy.join("project.inkapolicy"), FIRST.as_bytes()).and_without(&policy),
        ),
        // The policy file itself.
        (
            "a policy file that is not UTF-8",
            Is::PolicyNotRead,
            with(&policy, b"\xff\xfe"),
        ),
        (
            "a policy file that does not parse",
            Is::PolicyNotRead,
            with(&policy, no_policy.as_bytes()),
        ),
        (
            "a policy file whose phases do not read",
            Is::PolicyNotRead,
            with(
                &policy,
                FIRST.replace("current draft", "current cdr").as_bytes(),
            ),
        ),
        // The stored versions and the records.
        (
            "a stored version that is not UTF-8",
            Is::VersionsNotRead,
            with(&stored, b"\xff\xfe"),
        ),
        (
            "a stored version that does not hash to its name",
            Is::VersionsNotRead,
            with(&stored, second().as_bytes()),
        ),
        (
            "a stored version that hashes to its name and does not parse",
            Is::Read,
            with(&stored_no_policy, no_policy.as_bytes()),
        ),
        (
            "a line of a record file that is no record",
            Is::RecordsNotRead,
            with(&store.join("mallory.jsonl"), b"{}\n"),
        ),
        (
            "a line of a record file that is not UTF-8",
            Is::RecordsNotRead,
            with(&store.join("mallory.jsonl"), b"\xff\n"),
        ),
        (
            "a signed record on a part twice",
            Is::Read,
            with(
                &of_the_founder,
                format!("{founding}{signed}\n{signed}\n").as_bytes(),
            ),
        ),
        (
            "a copy of a signed record on a part whose signature does not verify",
            Is::RecordsNotRead,
            with(
                &of_the_founder,
                format!("{founding}{signed}\n{signed_copy}\n").as_bytes(),
            ),
        ),
        (
            "a record on a part in the file of another reviewer",
            Is::RecordsNotRead,
            with(
                &store.join("mallory.jsonl"),
                format!("{accepted}\n").as_bytes(),
            ),
        ),
        (
            "a record file named after its reviewer in another case",
            Is::Read,
            with(&store.join("FOUNDER.jsonl"), founding.as_bytes()).and_without(&of_the_founder),
        ),
        (
            "a record file that is a symbolic link",
            Is::RecordsNotRead,
            linked(founded.clone(), store.join("mallory.jsonl")),
        ),
        (
            "a record file that is a submodule",
            Is::RecordsNotRead,
            as_a_submodule(founded.clone(), store.join("mallory.jsonl")),
        ),
        // What a state holds where the stored views go is of the other
        // comparison, and keeps nothing of the versions from being read.
        (
            "a submodule below the directory of the stored views",
            Is::Read,
            as_a_submodule(founded.clone(), store.join("views/vendor")),
        ),
        (
            "a directory of the stored views that is a submodule",
            Is::Read,
            as_a_submodule(founded.clone(), store.join("views")),
        ),
        (
            "a stored view that is a symbolic link",
            Is::Read,
            linked(founded.clone(), store.join("views/linked.json")),
        ),
        (
            "a directory of the stored versions that is a submodule",
            Is::RecordsNotRead,
            as_a_submodule(without(&stored), store.join("policies")),
        ),
        (
            "a directory of the stored versions that is a symbolic link",
            Is::RecordsNotRead,
            linked(without(&stored), store.join("policies")),
        ),
    ];

    for (name, is, state) in &states {
        // Act: the state as the commit of a step whose parent has the
        // formal policy, and as the parent of a step whose commit has it;
        // by `inka eval` and by `inka eval --since`.
        let as_the_commit = |by_eval: bool| {
            of_the_versions(if by_eval {
                one_step_of(&project, state, &[("aaaaaaa", &founded)])
            } else {
                over_of(
                    &project,
                    &[("aaaaaaa", &founded), ("bbbbbbb", state)],
                    &[("bbbbbbb", &["aaaaaaa"])],
                )
            })
        };
        let as_a_parent = |by_eval: bool| {
            of_the_versions(if by_eval {
                one_step_of(&project, &founded, &[("aaaaaaa", state)])
            } else {
                over_of(
                    &project,
                    &[("aaaaaaa", state), ("bbbbbbb", &founded)],
                    &[("bbbbbbb", &["aaaaaaa"])],
                )
            })
        };

        // Assert: a state that is not read is said so, with what of it is
        // not read; one without a policy is checked, and fails the step
        // that takes the policy away; and nothing else is said.
        for by_eval in [true, false] {
            let how = if by_eval { "eval" } else { "eval --since" };
            assert_eq!(
                as_the_commit(by_eval),
                expected(*is, false, by_eval),
                "{name}, as the commit, by {how}"
            );
            assert_eq!(
                as_a_parent(by_eval),
                expected(*is, true, by_eval),
                "{name}, as a parent, by {how}"
            );
        }
    }
}

#[test]
fn a_restart_a_hold_keeps_from_being_formal_fails_the_step_that_releases_the_hold_and_no_other() {
    // Arrange: the chief holds a changed part of the policy in the file,
    // under the first version. The changed parts are then accepted under
    // no policy, as a restart, which the hold keeps from being formal;
    // and the hold is released.
    let mut project = founded();
    let first = commit(&project);
    let formal = Replaced::Version(project.policy_version());
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    let hold = project
        .apply_on_part(
            "carol",
            PartOperation::Hold {
                part: "role:lead".to_owned(),
                comment: Some("not this lead".to_owned()),
            },
            formal,
        )
        .expect("the hold is recorded");
    let with_the_hold = commit(&project);
    accept_again(&mut project, "role:chief");
    accept_again(&mut project, "role:lead");
    assert!(project.evaluate().policy_not_formal.is_some());
    let accepted = commit(&project);
    project
        .apply_on_part(
            "carol",
            PartOperation::Release {
                hold: hold.id(),
                comment: Some("so be it".to_owned()),
            },
            formal,
        )
        .expect("the release is recorded");
    assert_eq!(project.evaluate().policy_not_formal, None);
    let released = commit(&project);
    project.accept("bob", "cell");
    let after = commit(&project);

    // Act
    let since = over(
        &project,
        &[
            ("aaaaaaa", &first),
            ("bbbbbbb", &with_the_hold),
            ("ccccccc", &accepted),
            ("ddddddd", &released),
            ("eeeeeee", &after),
        ],
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["bbbbbbb"]),
            ("ddddddd", &["ccccccc"]),
            ("eeeeeee", &["ddddddd"]),
        ],
    );
    let while_held = one_step(&project, &accepted, &[("bbbbbbb", &with_the_hold)]);
    let at_the_release = one_step(&project, &released, &[("ccccccc", &accepted)]);
    let after_it = one_step(&project, &after, &[("ddddddd", &released)]);

    // Assert: the restart is made by the step in which it is formal, the
    // holds counted, and is reported for that step alone.
    assert_eq!(
        since,
        [
            "project.inkapolicy: the policy of commit ddddddd is formal and rests on no version \
             that is formal in its parent commit ccccccc: it is a restart of the policy, which \
             fails the check of the step that makes it"
        ]
    );
    assert_eq!(while_held, [] as [&str; 0]);
    assert_eq!(at_the_release.len(), 1, "{at_the_release:?}");
    assert!(
        at_the_release[0]
            .starts_with("project.inkapolicy: the policy of HEAD is formal and rests on no"),
        "{at_the_release:?}"
    );
    assert_eq!(after_it, [] as [&str; 0]);
}

#[test]
fn a_stored_version_of_a_parent_is_held_in_a_commit_that_takes_the_policy_away() {
    // Arrange: a commit whose manifest names no policy, and that removes a
    // stored version its parent holds.
    let project = founded();
    let founded = commit(&project);
    let stored = founded
        .keys()
        .find(|path| {
            path.extension().is_some_and(|ext| ext == "inkapolicy")
                && path.starts_with(project.store())
        })
        .expect("a stored version")
        .clone();
    let mut back = founded.clone();
    back.insert(
        project.dir.path().join("inka.toml"),
        b"[project]\nname = \"t\"\n\n[values]\nfiles = []\n".to_vec(),
    );
    back.remove(&stored);
    let name = said(&project, &stored.display().to_string());

    // Act
    let since = over(
        &project,
        &[("aaaaaaa", &founded), ("bbbbbbb", &back)],
        &[("bbbbbbb", &["aaaaaaa"])],
    );

    // Assert: the stored version is named, with the removal of the policy.
    assert_eq!(
        since,
        [
            "inka.toml: commit bbbbbbb has no policy, and a version of the policy was formal in \
             its parent commit aaaaaaa: the policy is removed, which fails the check of the \
             step that does it"
                .to_owned(),
            format!(
                "{name}: the stored version of the policy of parent commit aaaaaaa is removed \
                 or changed in commit bbbbbbb"
            ),
        ]
    );
}

#[test]
fn a_change_accepted_by_stating_a_version_that_was_replaced_fails_the_step_that_adds_the_record() {
    // Arrange: carol is the chief of the first version. The second makes
    // dave the chief in her place, and is formal. The policy in the file
    // then changes the lead. On one branch carol, who has left the role,
    // accepts the change, stating the first version, in which she was the
    // chief; on another dave accepts it, stating the second.
    let mut project = founded();
    let first = project.policy_version();
    write(&project, &FIRST.replace("{ carol }", "{ dave }"));
    project.accept_part("carol", "role:chief", Replaced::Version(first));
    assert_eq!(project.evaluate().policy_not_formal, None);
    let second = project.policy_version();
    let replaced = commit(&project);
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    let proposed = commit(&project);
    let mut elsewhere = project.fork();
    let by_carol = project.accept_part("carol", "role:lead", Replaced::Version(first));
    let accepted = commit(&project);
    elsewhere.accept_part("dave", "role:lead", Replaced::Version(second));
    let by_the_chief = commit_as_in(&elsewhere, &project);

    // Act
    let proposal = one_step(&project, &proposed, &[("bbbbbbb", &replaced)]);
    let stating_the_first = one_step(&project, &accepted, &[("ccccccc", &proposed)]);
    let squashed = one_step(&project, &accepted, &[("bbbbbbb", &replaced)]);
    let stating_the_second = one_step(&project, &by_the_chief, &[("ccccccc", &proposed)]);

    // Assert: the evaluation alone takes either, since the version each
    // states is formal. The step that adds carol's record fails: the
    // version it states has been replaced in the parent. The policy is no
    // restart, since it rests on a version that is formal there; it rests
    // on the first version and not on the second, which is the one in
    // force in the parent, whether the parent has the second in its file
    // or the proposal.
    assert_eq!(by_carol.policy_hash(), Some(first.to_string().as_str()));
    assert_eq!(project.evaluate().policy_not_formal, None);
    assert_eq!(elsewhere.evaluate().policy_not_formal, None);
    let found = [
        not_continued("HEAD", "the first parent commit of HEAD"),
        "records/carol.jsonl: line 2, which HEAD adds, is on a part of the policy and names a \
         version that has been replaced in a parent commit of HEAD"
            .to_owned(),
    ];
    assert_eq!(proposal, [] as [&str; 0]);
    assert_eq!(stating_the_first, found);
    assert_eq!(squashed, found);
    assert_eq!(stating_the_second, [] as [&str; 0]);
}

/// A record of `mallory` on the part `part` of the policy `of`, written
/// past the rules of recording, as by hand: `label`, about the hold `re`
/// when one is given, naming the version `names` or none.
fn by_hand(
    project: &Project,
    of: &str,
    part: &Part,
    label: Label,
    re: Option<&PartRecord>,
    names: Option<&str>,
) -> PartRecord {
    let mut map = inka_core::source::SourceMap::new();
    let file = map.add_file("p.inkapolicy".into(), of.to_owned());
    let parsed = inka_core::policy::parse(file, of);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let canonical = inka_core::policy::canonical::canonical(&parsed.policy);
    let name = part.to_string();
    let view_hash = canonical
        .parts
        .iter()
        .find(|found| found.name == name)
        .expect("the part")
        .hash;
    let timestamp: Timestamp = "2026-12-07T23:00:00Z".parse().expect("a timestamp");
    let record = PartRecord::new(PartFields {
        part: part.clone(),
        view_hash,
        label,
        comment: Some("not this one".to_owned()),
        re: re.map(PartRecord::id),
        reviewer: "mallory".to_owned(),
        timestamp,
        phase: Some("draft".to_owned()),
        until: None,
        policy_hash: names.map(str::to_owned),
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record");
    records::record_on_parts(
        &WorkingTree::new(project.dir.path()),
        &project.store(),
        (canonical.version, &canonical.text),
        std::slice::from_ref(&record),
    )
    .expect("the record is written");
    record
}

/// A hold of `mallory` on the role `lead` of the second version that
/// names no version, written past the rules of recording.
fn hold_naming_no_version(project: &Project) -> PartRecord {
    let lead = Part::Role("lead".to_owned());
    by_hand(project, &second(), &lead, Label::Hold, None, None)
}

/// What is said of line 1 of the file of `mallory`, a hold on `part` that
/// the commit named `commit` adds and that names no formal version.
fn hold_refused(commit: &str, part: &str) -> String {
    format!(
        "records/mallory.jsonl: line 1, which {commit} adds, is a hold on the part `{part}` of \
         the policy and names no formal version, while a formal version has that part: a hold \
         on a part names the version it is placed under, and one that names none keeps every \
         version that has the part from being formal"
    )
}

/// `FIRST` with one more role, a part no version before it has.
fn with_a_deputy() -> String {
    format!("role deputy {{ dan }}\n{FIRST}")
}

#[test]
fn a_hold_on_a_part_that_names_no_formal_version_fails_the_step_that_adds_it() {
    // Arrange: the second version is formal. One step then has a hold on
    // its changed part that names no version, which keeps it from being
    // formal, and a record of alice that names the first version, which
    // has then not been replaced in that commit.
    let mut project = founded();
    let first = commit(&project);
    replace_the_first(&mut project);
    let replaced = commit(&project);
    hold_naming_no_version(&project);
    assert!(project.evaluate().policy_not_formal.is_some());
    accept_under(&mut project, FIRST);
    let held = commit(&project);

    // The same with a hold that names a version that is not formal: a
    // text no one accepted.
    let mut other = founded();
    replace_the_first(&mut other);
    let other_replaced = commit(&other);
    write(&other, &second().replace("{ carol }", "{ dave }"));
    let proposed = version(&other);
    write(&other, &second());
    let lead = Part::Role("lead".to_owned());
    by_hand(&other, &second(), &lead, Label::Hold, None, Some(&proposed));
    assert!(other.evaluate().policy_not_formal.is_some());
    let naming_a_proposal = commit(&other);

    // Act
    let by_eval = one_step(&project, &held, &[("bbbbbbb", &replaced)]);
    let since = over(
        &project,
        &[
            ("aaaaaaa", &first),
            ("bbbbbbb", &replaced),
            ("ccccccc", &held),
        ],
        &[("bbbbbbb", &["aaaaaaa"]), ("ccccccc", &["bbbbbbb"])],
    );
    let of_a_proposal = one_step(&other, &naming_a_proposal, &[("bbbbbbb", &other_replaced)]);

    // Assert: the hold fails the step that adds it, by `inka eval` and
    // over a range, named by its file, its line, its commit and its part.
    assert_eq!(by_eval, [hold_refused("HEAD", "role:lead")]);
    assert_eq!(since, [hold_refused("commit ccccccc", "role:lead")]);
    assert_eq!(of_a_proposal, [hold_refused("HEAD", "role:lead")]);
}

#[test]
fn a_hold_that_names_no_version_on_a_part_the_version_in_force_alone_has_fails_too() {
    // Arrange: a version with a new role is formal, and a hold on that
    // role names no version. In the commit that has the hold, no formal
    // version has the part: the hold keeps the one that has it out.
    let mut project = founded();
    let first = project.policy_version();
    write(&project, &with_a_deputy());
    project.adopt_policy("carol", first);
    assert_eq!(project.evaluate().policy_not_formal, None);
    let adopted = commit(&project);
    let deputy = Part::Role("deputy".to_owned());
    by_hand(&project, &with_a_deputy(), &deputy, Label::Hold, None, None);
    assert!(project.evaluate().policy_not_formal.is_some());
    let held = commit(&project);

    // Act
    let by_eval = one_step(&project, &held, &[("bbbbbbb", &adopted)]);

    // Assert: a version that is formal in the parent has the part.
    assert_eq!(by_eval, [hold_refused("HEAD", "role:deputy")]);
}

#[test]
fn a_hold_that_names_a_formal_version_holds() {
    // Arrange: a hold as the recording writes it. Before the second
    // version is formal it names the version being replaced, and keeps the
    // second out; once the second is formal it names that one, which stays.
    // Each is a project of its own, and its commits are read in it.
    let hold = |project: &mut Project, replaced: Replaced| {
        project
            .apply_on_part(
                "carol",
                PartOperation::Hold {
                    part: "role:lead".to_owned(),
                    comment: Some("not this lead".to_owned()),
                },
                replaced,
            )
            .expect("the hold is recorded")
    };
    let mut proposing = founded();
    let founded = commit(&proposing);
    let first = proposing.policy_version();
    write(&proposing, &second());
    let before = hold(&mut proposing, Replaced::Version(first));
    assert_eq!(before.policy_version(), Some(first));
    assert!(proposing.evaluate().policy_not_formal.is_some());
    let held_before = commit(&proposing);

    let mut adopted = self::founded();
    replace_the_first(&mut adopted);
    let replaced = commit(&adopted);
    let second = adopted.policy_version();
    let after = hold(&mut adopted, Replaced::Version(second));
    assert_eq!(after.policy_version(), Some(second));
    assert_eq!(adopted.evaluate().policy_not_formal, None);
    let held_after = commit(&adopted);

    // Act
    let of_the_replaced = one_step(&proposing, &held_before, &[("aaaaaaa", &founded)]);
    let of_the_file = one_step(&adopted, &held_after, &[("bbbbbbb", &replaced)]);

    // Assert: the commits read are those of each project, with the hold
    // in the file of carol.
    for (project, commit) in [(&proposing, &held_before), (&adopted, &held_after)] {
        assert!(commit.contains_key(&project.store().join("carol.jsonl")));
    }
    assert_eq!(of_the_replaced, [] as [&str; 0]);
    assert_eq!(of_the_file, [] as [&str; 0]);
}

#[test]
fn a_hold_a_parent_has_already_is_not_placed_anew_by_a_line_that_writes_it_again() {
    // Arrange: while the first version is founded, a hold is recorded,
    // which names no version, as no version is formal. It is released,
    // and the policy accepted. A later commit has the line of the hold a
    // second time: the same record, which the store keeps once.
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        manifest_naming("project.inkapolicy"),
    )
    .expect("the manifest writes");
    write(&project, FIRST);
    let hold = project
        .apply_on_part(
            "carol",
            PartOperation::Hold {
                part: "role:lead".to_owned(),
                comment: Some("not this lead".to_owned()),
            },
            Replaced::None,
        )
        .expect("the hold is recorded");
    assert_eq!(hold.policy_hash(), None);
    project
        .apply_on_part(
            "carol",
            PartOperation::Release {
                hold: hold.id(),
                comment: Some("so be it".to_owned()),
            },
            Replaced::None,
        )
        .expect("the release is recorded");
    project.found_policy("founder");
    assert_eq!(project.evaluate().policy_not_formal, None);
    let accepted = commit(&project);
    let file = project.store().join("carol.jsonl");
    let lines = fs::read_to_string(&file).expect("the records read");
    let line = lines.lines().next().expect("the line of the hold");
    fs::write(&file, format!("{lines}{line}\n")).expect("the line is written again");
    assert_eq!(project.evaluate().policy_not_formal, None);
    let again = commit(&project);

    // Act
    let by_eval = one_step(&project, &again, &[("aaaaaaa", &accepted)]);
    let since = over(
        &project,
        &[("aaaaaaa", &accepted), ("bbbbbbb", &again)],
        &[("bbbbbbb", &["aaaaaaa"])],
    );

    // Assert: a formal version has the part now, and the hold is no hold
    // the commit places: the parent has the record.
    assert_ne!(accepted[&file], again[&file]);
    assert_eq!(by_eval, [] as [&str; 0]);
    assert_eq!(since, [] as [&str; 0]);
}

#[test]
fn a_hold_that_names_no_version_on_a_part_no_formal_version_has_holds() {
    // Arrange: a first version that is being founded, where no version is
    // formal and the recording itself names none.
    let mut founding = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        founding.dir.path().join("inka.toml"),
        manifest_naming("project.inkapolicy"),
    )
    .expect("the manifest writes");
    write(&founding, FIRST);
    let proposed = commit(&founding);
    let recorded = founding
        .apply_on_part(
            "carol",
            PartOperation::Hold {
                part: "role:lead".to_owned(),
                comment: Some("not this lead".to_owned()),
            },
            Replaced::None,
        )
        .expect("the hold is recorded");
    assert_eq!(recorded.policy_hash(), None);
    let held_while_founding = commit(&founding);

    // And a part that is new in a proposed version, held by hand under no
    // version: no formal version has a part of that name.
    let project = founded();
    let first = commit(&project);
    write(&project, &with_a_deputy());
    let deputy = Part::Role("deputy".to_owned());
    by_hand(&project, &with_a_deputy(), &deputy, Label::Hold, None, None);
    let held_on_a_new_part = commit(&project);

    // Act
    let while_founding = one_step(&founding, &held_while_founding, &[("aaaaaaa", &proposed)]);
    let on_a_new_part = one_step(&project, &held_on_a_new_part, &[("aaaaaaa", &first)]);

    // Assert
    assert_eq!(while_founding, [] as [&str; 0]);
    assert_eq!(on_a_new_part, [] as [&str; 0]);
}

#[test]
fn a_release_or_an_abstain_that_names_no_version_is_not_held_as_a_hold_is() {
    // Arrange: the second version is formal, with a hold on its changed
    // part that names it. An abstain on that part and a release of the
    // hold are then written by hand, naming no version.
    let mut project = founded();
    replace_the_first(&mut project);
    let second = project.policy_version();
    let hold = project
        .apply_on_part(
            "carol",
            PartOperation::Hold {
                part: "role:lead".to_owned(),
                comment: Some("not this lead".to_owned()),
            },
            Replaced::Version(second),
        )
        .expect("the hold is recorded");
    let with_the_hold = commit(&project);
    let lead = Part::Role("lead".to_owned());
    by_hand(&project, &self::second(), &lead, Label::Abstain, None, None);
    by_hand(
        &project,
        &self::second(),
        &lead,
        Label::Release,
        Some(&hold),
        None,
    );
    assert_eq!(project.evaluate().policy_not_formal, None);
    let released = commit(&project);

    // Act
    let by_eval = one_step(&project, &released, &[("bbbbbbb", &with_the_hold)]);

    // Assert: neither keeps a version from being formal.
    assert_eq!(by_eval, [] as [&str; 0]);
}

#[test]
fn a_hold_that_names_no_version_from_an_earlier_step_is_not_failed_again() {
    // Arrange: the hold is added in one commit. The commits after it have
    // it from their parent: a record of alice that names the first
    // version, which has not been replaced while the hold keeps the second
    // from being formal; and a release of the hold.
    let mut project = founded();
    let first = commit(&project);
    replace_the_first(&mut project);
    let replaced = commit(&project);
    let hold = hold_naming_no_version(&project);
    let with_the_hold = commit(&project);
    accept_under(&mut project, FIRST);
    assert!(project.evaluate().policy_not_formal.is_some());
    let recorded = commit(&project);
    let lead = Part::Role("lead".to_owned());
    by_hand(
        &project,
        &second(),
        &lead,
        Label::Release,
        Some(&hold),
        None,
    );
    assert_eq!(project.evaluate().policy_not_formal, None);
    let released = commit(&project);
    let commits = [
        ("aaaaaaa", &first),
        ("bbbbbbb", &replaced),
        ("ccccccc", &with_the_hold),
        ("ddddddd", &recorded),
        ("eeeeeee", &released),
    ];

    // Act
    let from_before = over(
        &project,
        &commits,
        &[
            ("ccccccc", &["bbbbbbb"]),
            ("ddddddd", &["ccccccc"]),
            ("eeeeeee", &["ddddddd"]),
        ],
    );
    let from_after = over(
        &project,
        &commits,
        &[("ddddddd", &["ccccccc"]), ("eeeeeee", &["ddddddd"])],
    );
    let after_it = one_step(&project, &recorded, &[("ccccccc", &with_the_hold)]);
    let at_the_release = one_step(&project, &released, &[("ddddddd", &recorded)]);

    // Assert: the hold fails the step that adds it and no step after it.
    // A range, or a step, that starts after it says nothing of the hold,
    // and passes the record that names the first version: the evaluation
    // reports the policy as not accepted for as long as the hold is in
    // force, and names the hold.
    assert_eq!(from_before, [hold_refused("commit ccccccc", "role:lead")]);
    assert_eq!(from_after, [] as [&str; 0]);
    assert_eq!(after_it, [] as [&str; 0]);
    assert_eq!(at_the_release, [] as [&str; 0]);
}

#[test]
fn a_version_put_back_fails_one_step_and_is_the_policy_of_the_steps_after_it() {
    // Arrange: the second version is formal; a commit puts the first back
    // in the file, and the next has a record under it.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    write(&project, FIRST);
    let back = commit(&project);
    project.accept("alice", "cell");
    let after = commit(&project);

    // Act
    let since = over(
        &project,
        &[
            ("bbbbbbb", &replaced),
            ("ccccccc", &back),
            ("ddddddd", &after),
        ],
        &[("ccccccc", &["bbbbbbb"]), ("ddddddd", &["ccccccc"])],
    );

    // Assert: the step that puts it back, and no step after it. The
    // version in the file, formal there, has not been replaced, whatever
    // rests on it.
    assert_eq!(
        since,
        [
            "project.inkapolicy: the policy of commit ccccccc is a version that has been \
             replaced in its parent commit bbbbbbb: it is put back, which fails the check of the \
             step that does it"
        ]
    );
}

/// Two branches that part at the first version, as commits of the first:
/// on `ours` the second version is formal; on the other the lead is erin
/// and then frank, in two versions that are formal one after the other.
/// The merge has the policy file of `ours` and the records of both.
/// Returns `ours`, the text of the version with erin, and the commits: the
/// two branches and the merge.
fn merged_with_a_longer_branch() -> (Project, String, [Files; 3]) {
    let mut ours = founded();
    let mut theirs = ours.fork();
    replace_the_first(&mut ours);
    let one = commit(&ours);
    let first = theirs.policy_version();
    let with_erin = FIRST.replace("{ alice }", "{ erin }");
    write(&theirs, &with_erin);
    theirs.accept_part("carol", "role:lead", Replaced::Version(first));
    let middle = theirs.policy_version();
    write(&theirs, &FIRST.replace("{ alice }", "{ frank }"));
    theirs.accept_part("carol", "role:lead", Replaced::Version(middle));
    assert_eq!(theirs.evaluate().policy_not_formal, None);
    let other = commit_as_in(&theirs, &ours);
    ours.merge(&theirs);
    let merged = commit(&ours);
    (ours, with_erin, [one, other, merged])
}

#[test]
fn a_version_that_a_formal_version_beside_the_one_in_the_file_rests_on_has_been_replaced() {
    // Arrange: the merge of two branches, one of which replaced the first
    // version twice. A record then names the version in the middle of that
    // branch, which the policy in the file does not rest on.
    let (mut ours, with_erin, [one, other, merged]) = merged_with_a_longer_branch();
    accept_under(&mut ours, &with_erin);
    let added = commit(&ours);

    // Act
    let of_the_merge = one_step(&ours, &merged, &[("bbbbbbb", &one), ("ccccccc", &other)]);
    let by_eval = one_step(&ours, &added, &[("ddddddd", &merged)]);

    // Assert: any formal version that rests on it is enough.
    assert_eq!(of_the_merge, [] as [&str; 0]);
    assert_eq!(by_eval.len(), 1, "{by_eval:?}");
    assert!(
        by_eval[0].starts_with("records/alice.jsonl: line 1, which HEAD adds, names a version"),
        "{by_eval:?}"
    );
}

#[test]
fn a_formal_version_beside_the_one_in_force_put_in_the_file_fails_the_step_that_does_it() {
    // Arrange: the merge of two branches that each replaced the first
    // version, with the policy of the first. A later step puts the policy
    // of the other branch in the file, and has a record under it; a step
    // after that one adds a record.
    let (mut ours, _, [_, _, merged]) = merged_with_a_longer_branch();
    write(&ours, &FIRST.replace("{ alice }", "{ frank }"));
    assert_eq!(ours.evaluate().policy_not_formal, None);
    ours.accept("frank", "cell");
    let switched = commit(&ours);
    ours.accept("carol", "root");
    let after = commit(&ours);

    // Act
    let by_eval = one_step(&ours, &switched, &[("ddddddd", &merged)]);
    let after_it = one_step(&ours, &after, &[("eeeeeee", &switched)]);
    let since = over(
        &ours,
        &[
            ("ddddddd", &merged),
            ("eeeeeee", &switched),
            ("fffffff", &after),
        ],
        &[("eeeeeee", &["ddddddd"]), ("fffffff", &["eeeeeee"])],
    );

    // Assert: the version is formal in the parent, and no formal version
    // rests on it, so that it is no restart and is not put back. It is not
    // the version in force in the parent and does not rest on it: nothing
    // was accepted under the version in force. The step that switches
    // fails, and no step after it.
    assert_eq!(
        by_eval,
        [not_continued("HEAD", "the first parent commit of HEAD")]
    );
    assert_eq!(after_it, [] as [&str; 0]);
    assert_eq!(
        since,
        [not_continued("commit eeeeeee", "its parent commit ddddddd")]
    );
}

#[test]
fn after_a_restart_a_record_under_a_version_left_behind_passes_while_a_change_is_proposed() {
    // Arrange: the policy is restarted. A further change is then proposed
    // in the file, and is not formal; with it in the file, alice records
    // under the first version, which was formal before the restart.
    let mut project = founded();
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    accept_again(&mut project, "role:chief");
    accept_again(&mut project, "role:lead");
    assert_eq!(project.evaluate().policy_not_formal, None);
    let restarted = commit(&project);
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ erin }"),
    );
    assert!(project.evaluate().policy_not_formal.is_some());
    let proposed = commit(&project);
    accept_under(&mut project, FIRST);
    let under_the_old = commit(&project);

    // Act
    let while_proposed = one_step(&project, &under_the_old, &[("ccccccc", &proposed)]);
    let squashed = one_step(&project, &under_the_old, &[("bbbbbbb", &restarted)]);

    // Assert: what the check does not claim. Which versions a restart left
    // behind is read with a formal version in the file, and the commit has
    // none; one step from the restarted commit passes as well, since the
    // line must be failed by the commit too.
    assert_eq!(while_proposed, [] as [&str; 0]);
    assert_eq!(squashed, [] as [&str; 0]);
}

#[test]
fn a_merge_that_takes_a_restart_from_one_parent_is_not_the_step_that_makes_it() {
    // Arrange: two branches part at the first version. One restarts the
    // policy; on the other alice accepts under the first. The merge has
    // the policy file of the first branch and the records of both.
    let mut ours = founded();
    let base = commit(&ours);
    let mut theirs = ours.fork();
    write(
        &ours,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    accept_again(&mut ours, "role:chief");
    accept_again(&mut ours, "role:lead");
    assert_eq!(ours.evaluate().policy_not_formal, None);
    let restarted = commit(&ours);
    theirs.accept("alice", "cell");
    let recorded = commit_as_in(&theirs, &ours);
    ours.merge(&theirs);
    let merged = commit(&ours);

    // Act
    let of_the_restart = one_step(&ours, &restarted, &[("aaaaaaa", &base)]);
    let of_the_merge = one_step(
        &ours,
        &merged,
        &[("bbbbbbb", &restarted), ("ccccccc", &recorded)],
    );

    // Assert: the restart fails the step that makes it. The policy of the
    // merge is formal in one parent, which is enough.
    assert_eq!(of_the_restart.len(), 1, "{of_the_restart:?}");
    assert_eq!(of_the_merge, [] as [&str; 0]);
}

/// Two branches that part at the first version, each of which made a
/// version of its own formal: on `ours` the lead is bob, on the other
/// erin. Returns the two, the other not merged yet, the text of the
/// version of the other, and the commits: the first version, and the two
/// branches.
fn two_branches() -> (Project, Project, String, [Files; 3]) {
    let mut ours = founded();
    let base = commit(&ours);
    let mut theirs = ours.fork();
    replace_the_first(&mut ours);
    let one = commit(&ours);
    let first = theirs.policy_version();
    let with_erin = FIRST.replace("{ alice }", "{ erin }");
    write(&theirs, &with_erin);
    theirs.accept_part("carol", "role:lead", Replaced::Version(first));
    assert_eq!(theirs.evaluate().policy_not_formal, None);
    let other = commit_as_in(&theirs, &ours);
    (ours, theirs, with_erin, [base, one, other])
}

/// The lines of `found` that are not said of a record line: the parents
/// of a step that is put together here do not always hold the lines a
/// commit of a history would have from them.
fn not_of_a_line(found: Vec<String>) -> Vec<String> {
    found
        .into_iter()
        .filter(|line| !line.starts_with("records/"))
        .collect()
}

/// `commit` with `policy` as its policy file.
fn with_policy(project: &Project, commit: &Files, policy: &str) -> Files {
    let mut commit = commit.clone();
    commit.insert(
        project.dir.path().join("project.inkapolicy"),
        policy.as_bytes().to_vec(),
    );
    commit
}

#[test]
fn a_merge_has_the_policy_of_its_first_parent_whichever_branch_is_merged_into_it() {
    // Arrange: two branches that each replaced the first version. The
    // merge has the records and the stored versions of both, and the
    // policy file of one or of the other.
    let (ours, theirs, with_erin, [base, one, other]) = two_branches();
    ours.merge(&theirs);
    let keeping_ours = commit(&ours);
    let taking_theirs = with_policy(&ours, &keeping_ours, &with_erin);
    let into_ours = [("bbbbbbb", &one), ("ccccccc", &other)];
    let into_theirs = [("ccccccc", &other), ("bbbbbbb", &one)];

    // Act
    let ours_into_ours = one_step(&ours, &keeping_ours, &into_ours);
    let theirs_into_ours = one_step(&ours, &taking_theirs, &into_ours);
    let theirs_into_theirs = one_step(&ours, &taking_theirs, &into_theirs);
    let ours_into_theirs = one_step(&ours, &keeping_ours, &into_theirs);
    let since = over(
        &ours,
        &[
            ("aaaaaaa", &base),
            ("bbbbbbb", &one),
            ("ccccccc", &other),
            ("ddddddd", &taking_theirs),
        ],
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["aaaaaaa"]),
            ("ddddddd", &["bbbbbbb", "ccccccc"]),
        ],
    );

    // Assert: the first parent alone says which version is in force. The
    // version of the branch that is merged is formal in a parent, has been
    // replaced in none, and is not the policy of the merge all the same.
    let of_head = [not_continued("HEAD", "the first parent commit of HEAD")];
    assert_eq!(ours_into_ours, [] as [&str; 0]);
    assert_eq!(theirs_into_ours, of_head);
    assert_eq!(theirs_into_theirs, [] as [&str; 0]);
    assert_eq!(ours_into_theirs, of_head);
    assert_eq!(
        since,
        [not_continued(
            "commit ddddddd",
            "its first parent commit bbbbbbb"
        )]
    );
}

#[test]
fn a_merge_whose_policy_rests_on_the_version_of_its_first_parent_holds() {
    // Arrange: two branches that each replaced the first version. The
    // merge has a further version, which changes the lead again and is
    // accepted by the chief in a record that names the version of `ours`.
    let (mut ours, theirs, _, [_, one, other]) = two_branches();
    let of_ours = ours.policy_version();
    ours.merge(&theirs);
    write(&ours, &FIRST.replace("{ alice }", "{ grace }"));
    ours.accept_part("carol", "role:lead", Replaced::Version(of_ours));
    assert_eq!(ours.evaluate().policy_not_formal, None);
    let merged = commit(&ours);

    // Act
    let into_ours = one_step(&ours, &merged, &[("bbbbbbb", &one), ("ccccccc", &other)]);
    let into_theirs = one_step(&ours, &merged, &[("ccccccc", &other), ("bbbbbbb", &one)]);

    // Assert: it continues from the branch whose version it names, and
    // from that one alone.
    assert_eq!(into_ours, [] as [&str; 0]);
    assert_eq!(
        into_theirs,
        [not_continued("HEAD", "the first parent commit of HEAD")]
    );
}

#[test]
fn a_change_that_replaces_the_version_in_force_holds_in_one_step_and_in_two() {
    // Arrange: the second version is proposed in one commit and accepted
    // in the next, under the first; then a third, in the same way, under
    // the second, with a formal version of another branch beside it.
    let (mut ours, theirs, _, [base, _, _]) = two_branches();
    let accepted = commit(&ours);
    let proposed = with_policy(&ours, &base, &second());
    let of_ours = ours.policy_version();
    ours.merge(&theirs);
    let merged = commit(&ours);
    write(&ours, &FIRST.replace("{ alice }", "{ grace }"));
    assert!(ours.evaluate().policy_not_formal.is_some());
    let proposed_again = commit(&ours);
    ours.accept_part("carol", "role:lead", Replaced::Version(of_ours));
    assert_eq!(ours.evaluate().policy_not_formal, None);
    let accepted_again = commit(&ours);

    // Act
    let commits = [
        ("aaaaaaa", &base),
        ("bbbbbbb", &proposed),
        ("ccccccc", &accepted),
        ("ddddddd", &merged),
        ("eeeeeee", &proposed_again),
        ("fffffff", &accepted_again),
    ];
    let since = over(
        &ours,
        &commits,
        &[
            ("bbbbbbb", &["aaaaaaa"]),
            ("ccccccc", &["bbbbbbb"]),
            ("eeeeeee", &["ddddddd"]),
            ("fffffff", &["eeeeeee"]),
        ],
    );
    let squashed = one_step(&ours, &accepted, &[("aaaaaaa", &base)]);
    let squashed_again = one_step(&ours, &accepted_again, &[("ddddddd", &merged)]);

    // Assert: a proposal is held to nothing, and the step that makes it
    // formal has a version that rests on the one in force.
    assert_eq!(since, [] as [&str; 0]);
    assert_eq!(squashed, [] as [&str; 0]);
    assert_eq!(squashed_again, [] as [&str; 0]);
}

#[test]
fn a_proposal_made_formal_by_the_acceptances_of_another_branch_fails_the_step_that_does_it() {
    // Arrange: two branches that each replaced the first version. On
    // `ours`, a commit puts the text of the version of the other branch in
    // the file: its acceptances are not there, and it is a proposal. The
    // next commit takes the records of the other branch, which were
    // written under the first version, and the text is formal by them.
    let (ours, theirs, with_erin, [_, one, other]) = two_branches();
    let proposed = with_policy(&ours, &one, &with_erin);
    write(&ours, &with_erin);
    assert!(ours.evaluate().policy_not_formal.is_some());
    ours.merge(&theirs);
    assert_eq!(ours.evaluate().policy_not_formal, None);
    let formal = commit(&ours);

    // Act
    let commits = [
        ("bbbbbbb", &one),
        ("ccccccc", &other),
        ("ddddddd", &proposed),
        ("eeeeeee", &formal),
    ];
    let since = over(
        &ours,
        &commits,
        &[("ddddddd", &["bbbbbbb"]), ("eeeeeee", &["ddddddd"])],
    );
    let by_eval = one_step(&ours, &formal, &[("ddddddd", &proposed)]);
    let as_a_merge = one_step(
        &ours,
        &formal,
        &[("ddddddd", &proposed), ("ccccccc", &other)],
    );

    // Assert: the proposal passes, and the step in which it is formal is
    // held to the version in force in its first parent: the one formal
    // version there that has not been replaced, which the proposal does
    // not rest on. A step that adds the acceptance itself fails by that
    // line as well; a merge adds no line, and fails all the same.
    let of_head = not_continued("HEAD", "the first parent commit of HEAD");
    assert_eq!(
        since,
        [
            not_continued("commit eeeeeee", "its parent commit ddddddd"),
            "records/carol.jsonl: line 2, which commit eeeeeee adds, is on a part of the \
             policy and names a version that has been replaced in its parent commit ddddddd"
                .to_owned()
        ]
    );
    assert_eq!(
        by_eval,
        [
            of_head.clone(),
            "records/carol.jsonl: line 2, which HEAD adds, is on a part of the policy and \
             names a version that has been replaced in a parent commit of HEAD"
                .to_owned()
        ]
    );
    assert_eq!(as_a_merge, [of_head]);
}

#[test]
fn a_proposal_made_on_one_of_two_formal_versions_that_are_not_replaced_passes_on_either() {
    // Arrange: the merge of two branches that each replaced the first
    // version, with the policy of `ours`. A further version is proposed in
    // one commit, and accepted in the next in a record that names the
    // version of the other branch.
    let (mut ours, theirs, _, _) = two_branches();
    let of_theirs = theirs.policy_version();
    ours.merge(&theirs);
    write(&ours, &FIRST.replace("{ alice }", "{ grace }"));
    let proposed = commit(&ours);
    ours.accept_part("carol", "role:lead", Replaced::Version(of_theirs));
    assert_eq!(ours.evaluate().policy_not_formal, None);
    let accepted = commit(&ours);

    // Act
    let by_eval = one_step(&ours, &accepted, &[("eeeeeee", &proposed)]);

    // Assert: what the check does not claim. The parent has a proposal in
    // its file and two formal versions that have not been replaced; which
    // of them the proposal was made on is not read from it, and a version
    // that rests on either passes.
    assert_eq!(by_eval, [] as [&str; 0]);
}

#[test]
fn a_first_parent_without_a_policy_says_nothing_of_the_version_in_force() {
    // Arrange: two branches that each replaced the first version, and a
    // merge with the policy of the other. Its first parent is a commit
    // without a manifest, or one whose manifest names no policy.
    let (ours, theirs, with_erin, [_, one, other]) = two_branches();
    ours.merge(&theirs);
    let taking_theirs = with_policy(&ours, &commit(&ours), &with_erin);
    let root = ours.dir.path();
    let no_project: Files = [(root.join("notes.txt"), b"notes\n".to_vec())].into();
    let mut naming_none = Files::new();
    naming_none.insert(
        root.join("inka.toml"),
        b"[project]\nname = \"t\"\n\n[values]\nfiles = []\n".to_vec(),
    );

    // Act
    let after_no_project = one_step(
        &ours,
        &taking_theirs,
        &[("aaaaaaa", &no_project), ("ccccccc", &other)],
    );
    let after_no_policy = one_step(
        &ours,
        &taking_theirs,
        &[("aaaaaaa", &naming_none), ("ccccccc", &other)],
    );
    let of_no_project_itself = one_step(&ours, &no_project, &[("aaaaaaa", &no_project)]);
    let after_ours = one_step(
        &ours,
        &taking_theirs,
        &[("bbbbbbb", &one), ("aaaaaaa", &no_project)],
    );

    // Assert: no version is in force in a commit that has no policy.
    assert_eq!(not_of_a_line(after_no_project), [] as [&str; 0]);
    assert_eq!(not_of_a_line(after_no_policy), [] as [&str; 0]);
    assert_eq!(of_no_project_itself, [] as [&str; 0]);
    assert_eq!(
        not_of_a_line(after_ours),
        [not_continued("HEAD", "the first parent commit of HEAD")]
    );
}

#[test]
fn a_first_parent_that_is_not_read_has_the_step_not_checked_and_never_continued_from_another() {
    // Arrange: two branches that each replaced the first version, and a
    // merge with the policy of the other. The manifest of one parent names
    // a policy file that the parent does not hold.
    let (ours, theirs, with_erin, [_, one, other]) = two_branches();
    ours.merge(&theirs);
    let taking_theirs = Snapshot::of(&with_policy(&ours, &commit(&ours), &with_erin));
    let not_read = Snapshot::of(&one).and_naming("missing.inkapolicy");
    let other_not_read = Snapshot::of(&other).and_naming("missing.inkapolicy");
    let (one, other) = (Snapshot::of(&one), Snapshot::of(&other));

    // Act
    let first_not_read = one_step_of(
        &ours,
        &taking_theirs,
        &[("bbbbbbb", &not_read), ("ccccccc", &other)],
    );
    let first_not_read_before_ours = one_step_of(
        &ours,
        &taking_theirs,
        &[("ccccccc", &other_not_read), ("bbbbbbb", &one)],
    );
    let second_not_read = one_step_of(
        &ours,
        &taking_theirs,
        &[("bbbbbbb", &one), ("ccccccc", &not_read)],
    );

    // Assert: the step is said not to be checked. A first parent that is
    // not read is not passed over for the next one, whether the version
    // of the merge is the one in force there or not: the next parent is
    // not the first. A first parent that reads is held to, whatever the
    // other is.
    let not_checked = "inka.toml: the policy file the manifest of a parent commit of HEAD names \
                       cannot be read from that commit, so the versions of the policy of HEAD \
                       were not checked against the history";
    assert_eq!(not_of_a_line(first_not_read), [not_checked]);
    assert_eq!(not_of_a_line(first_not_read_before_ours), [not_checked]);
    assert_eq!(
        not_of_a_line(second_not_read),
        [
            not_checked.to_owned(),
            not_continued("HEAD", "the first parent commit of HEAD")
        ]
    );
}

/// What the check of one step says of the versions of the commit `head`
/// against two parents, by what it is: that the step was not checked, what
/// it breaks of the policy as a whole, and `what`. A record line that is
/// said beside those is left out: the parents of a step that is put
/// together here do not always hold the lines a commit of a history would
/// have from them.
fn of_two_parents(
    project: &Project,
    head: &Files,
    parents: [&Snapshot; 2],
    what: &What,
) -> BTreeSet<What> {
    let storage = InMemory::new();
    for (path, content) in head {
        storage.put(path.clone(), content.clone());
    }
    storage.set_history(Ok(Committed {
        id: String::new(),
        full_id: String::new(),
        head: head.clone(),
        links: BTreeSet::new(),
        submodules: BTreeSet::new(),
        parents: vec![parent("aaaaaaa", parents[0]), parent("bbbbbbb", parents[1])],
    }));
    let of_the_policy = [
        What::Restart,
        What::PutBack,
        What::NotContinued,
        What::PolicyRemoved,
    ];
    check(project.dir.path(), &storage, Issuers::shipped())
        .expect("the history is read")
        .into_iter()
        .map(|found| found.what)
        .filter(|found| found.is_not_checked() || of_the_policy.contains(found) || found == what)
        .collect()
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_finding_is_reported_only_when_every_parent_it_rests_on_was_read() {
    // Arrange: one step of two parents for each thing the versions of the
    // policy hold a commit to, in which both parents show it.
    struct Row {
        project: Project,
        head: Files,
        parents: [Files; 2],
        what: What,
        /// What a first parent that was read establishes by itself where
        /// `what` is not reported, the other parent not being read.
        of_the_first_alone: Option<What>,
    }
    let mut rows = Vec::new();

    // A restart: no parent has a formal version the policy rests on.
    let mut project = founded();
    let first = commit(&project);
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    accept_again(&mut project, "role:chief");
    accept_again(&mut project, "role:lead");
    assert_eq!(project.evaluate().policy_not_formal, None);
    rows.push(Row {
        head: commit(&project),
        parents: [first.clone(), first],
        project,
        what: What::Restart,
        // The policy is not the one in force in the first parent either,
        // which the first parent says whatever the other holds.
        of_the_first_alone: Some(What::NotContinued),
    });

    // A version put back, a record on a node and a record on a part under
    // a replaced version: one parent has replaced the version.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    rows.push(Row {
        head: with_policy(&project, &replaced, FIRST),
        parents: [replaced.clone(), replaced.clone()],
        project,
        what: What::PutBack,
        of_the_first_alone: None,
    });
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    accept_under(&mut project, FIRST);
    rows.push(Row {
        head: commit(&project),
        parents: [replaced.clone(), replaced],
        project,
        what: What::ReplacedOnNode(1),
        of_the_first_alone: None,
    });
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    let first = first_version(&project);
    judge_naming(&project, "erin", Label::Accept, &first);
    rows.push(Row {
        head: commit(&project),
        parents: [replaced.clone(), replaced],
        project,
        what: What::ReplacedOnPart(1),
        of_the_first_alone: None,
    });

    // A hold on a part that names no version: a formal version has a part
    // of that name, in the commit as in each parent.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    hold_naming_no_version(&project);
    rows.push(Row {
        head: commit(&project),
        parents: [replaced.clone(), replaced],
        project,
        what: What::HoldNamesNoFormalVersion {
            line: 1,
            part: "role:lead".to_owned(),
        },
        of_the_first_alone: None,
    });

    // A policy taken away: one parent has a policy and a formal version.
    let project = founded();
    let with_a_policy = commit(&project);
    let mut without = with_a_policy.clone();
    without.insert(
        project.dir.path().join("inka.toml"),
        b"[project]\nname = \"t\"\n\n[values]\nfiles = []\n".to_vec(),
    );
    rows.push(Row {
        head: without,
        parents: [with_a_policy.clone(), with_a_policy],
        project,
        what: What::PolicyRemoved,
        of_the_first_alone: None,
    });

    // A policy that does not continue: the first parent says which
    // version is in force.
    let (ours, theirs, with_erin, [_, one, other]) = two_branches();
    ours.merge(&theirs);
    rows.push(Row {
        head: with_policy(&ours, &commit(&ours), &with_erin),
        parents: [one, other],
        project: ours,
        what: What::NotContinued,
        of_the_first_alone: None,
    });

    for row in &rows {
        let what = &row.what;
        let rests_on = what.rests_on().expect("a finding of the versions");
        let read = |files: &Files| Snapshot::of(files);
        // A parent whose manifest names a policy file it does not hold is
        // not read.
        let not_read = |files: &Files| Snapshot::of(files).and_naming("missing.inkapolicy");
        let [first, other] = &row.parents;

        // Act
        let all_read = of_two_parents(&row.project, &row.head, [&read(first), &read(other)], what);
        let first_not_read = of_two_parents(
            &row.project,
            &row.head,
            [&not_read(first), &read(other)],
            what,
        );
        let other_not_read = of_two_parents(
            &row.project,
            &row.head,
            [&read(first), &not_read(other)],
            what,
        );

        // Assert: with every parent read, the finding and nothing else.
        // With a parent that is not read, the step is said not to be
        // checked, and the finding is reported only when the parents it
        // rests on were read.
        let (first_alone, other_alone) = match rests_on {
            RestsOn::OneParent => (true, true),
            RestsOn::TheFirstParent => (true, false),
            RestsOn::EveryParent => (false, false),
        };
        let expected = |reported: bool, also: Option<What>| -> BTreeSet<What> {
            [
                Some(What::ParentPolicyUnread),
                reported.then(|| what.clone()),
                also,
            ]
            .into_iter()
            .flatten()
            .collect()
        };
        assert_eq!(
            all_read,
            BTreeSet::from([what.clone()]),
            "{what:?}, every parent read"
        );
        assert_eq!(
            first_not_read,
            expected(other_alone, None),
            "{what:?}, the first parent not read"
        );
        assert_eq!(
            other_not_read,
            expected(first_alone, row.of_the_first_alone.clone()),
            "{what:?}, the other parent not read"
        );
    }
    // Every class of finding is in the table.
    let classes: Vec<RestsOn> = (rows.iter())
        .filter_map(|row| row.what.rests_on())
        .collect();
    for class in [
        RestsOn::OneParent,
        RestsOn::TheFirstParent,
        RestsOn::EveryParent,
    ] {
        assert!(classes.contains(&class), "{class:?}");
    }
}

#[test]
fn a_merge_that_keeps_the_policy_of_a_first_parent_that_is_not_read_is_not_said_to_restart() {
    // Arrange: a merge keeps the formal policy of its first parent. Its
    // second parent is a history of its own, with a formal policy that has
    // nothing in common with that one.
    let ours = founded();
    let kept = commit(&ours);
    let mut theirs = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        theirs.dir.path().join("inka.toml"),
        manifest_naming("project.inkapolicy"),
    )
    .expect("the manifest writes");
    write(
        &theirs,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    theirs.found_policy("grace");
    let unrelated = commit_as_in(&theirs, &ours);
    ours.merge(&theirs);
    let merged = commit(&ours);
    let read = |files: &Files| Snapshot::of(files);
    let not_read = Snapshot::of(&kept).and_naming("missing.inkapolicy");

    // Act
    let all_read = of_two_parents(
        &ours,
        &merged,
        [&read(&kept), &read(&unrelated)],
        &What::Restart,
    );
    let first_not_read = of_two_parents(
        &ours,
        &merged,
        [&not_read, &read(&unrelated)],
        &What::Restart,
    );

    // Assert: the merge is no restart when its first parent reads. When
    // it does not, the parent that is left is not the ground of one: the
    // step is said not to be checked, and nothing else.
    assert_eq!(all_read, BTreeSet::new());
    assert_eq!(first_not_read, BTreeSet::from([What::ParentPolicyUnread]));
}

#[test]
fn a_line_is_not_said_to_be_added_while_a_parent_holds_a_link_where_its_file_goes() {
    // Arrange: the second version is formal, and a merge has a record of
    // alice that names the first. One parent holds a symbolic link where
    // the file of alice goes: which lines it has there is not known.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = Snapshot::of(&commit(&project));
    accept_under(&mut project, FIRST);
    let with_a_line = Snapshot::of(&commit(&project));
    let mut linked = replaced.clone();
    linked.links.insert(project.store().join("alice.jsonl"));
    let not_checked = "records: the records of a parent commit of HEAD cannot be read, so the \
                       versions of the policy of HEAD were not checked against the history";

    // Act
    let both_read = of_the_versions(one_step_of(
        &project,
        &with_a_line,
        &[("aaaaaaa", &replaced), ("bbbbbbb", &replaced)],
    ));
    let one_linked = of_the_versions(one_step_of(
        &project,
        &with_a_line,
        &[("aaaaaaa", &replaced), ("bbbbbbb", &linked)],
    ));

    // Assert: the line is added, and fails, when no parent has it. A
    // parent that may have it is not one that lacks it.
    assert_eq!(both_read.len(), 1, "{both_read:?}");
    assert!(
        both_read[0].contains("line 1, which HEAD adds"),
        "{both_read:?}"
    );
    assert_eq!(one_linked, [not_checked]);
}

#[test]
fn what_a_commit_holds_where_the_stored_views_go_keeps_no_version_from_being_checked() {
    // Arrange: a step that puts a replaced version back in the policy
    // file, so that the check of the versions has something to say; its
    // commit holds a submodule below the directory of the stored views,
    // or a stored view as a symbolic link, or a submodule where the
    // stored versions go.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = Snapshot::of(&commit(&project));
    write(&project, FIRST);
    project.accept("alice", "cell");
    let back = Snapshot::of(&commit(&project));
    let store = project.store();
    let holding = |links: &[&str], submodules: &[&str]| {
        let mut state = back.clone();
        state.links.extend(links.iter().map(|at| store.join(at)));
        (state.submodules).extend(submodules.iter().map(|at| store.join(at)));
        state
    };
    let step = |state: &Snapshot| one_step_of(&project, state, &[("bbbbbbb", &replaced)]);

    // Act
    let plain = step(&back);
    let with_a_submodule = step(&holding(&[], &["views/vendor"]));
    let with_a_link = step(&holding(&["views/linked.json"], &[]));
    let versions_as_a_submodule = step(&holding(&[], &["policies"]));

    // Assert: the versions are checked as in the commit without either,
    // and the link is said by the comparison of the stored views. A
    // submodule where the stored versions go is of the
    // store the versions are read from, and they are not checked.
    let of_the_plain = of_the_versions(plain);
    assert_eq!(of_the_plain.len(), 1, "{of_the_plain:?}");
    assert!(
        of_the_plain[0].contains("it is put back"),
        "{of_the_plain:?}"
    );
    assert_eq!(of_the_versions(with_a_submodule), of_the_plain);
    assert_eq!(of_the_versions(with_a_link.clone()), of_the_plain);
    assert!(
        with_a_link.contains(
            &"records/views/linked.json: a symbolic link in HEAD: a record file committed as \
              a symbolic link cannot be checked against the history; commit the file itself"
                .to_owned()
        ),
        "{with_a_link:?}"
    );
    assert_eq!(
        of_the_versions(versions_as_a_submodule),
        expected(Is::RecordsNotRead, false, true)
    );
}

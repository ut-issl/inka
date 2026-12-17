//! The check of the versions of the policy against the history
//! (`docs/en/design/policy-language.md` → Reviewing the policy, the check
//! against the history): a record line a commit adds must not name a
//! version that has been replaced in the commit and in its parent, or, on a
//! part, in the parent; a step whose policy rests on no version that is
//! formal in the parent is a restart, and one whose policy has been
//! replaced in the parent puts a replaced version back: each fails that step
//! and no step after it.
//!
//! Each test writes a project as a reviewer would, takes what it holds at
//! each point as a commit, and gives the commits to a storage in memory as
//! its history.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use inka_core::history::{check, check_since};
use inka_core::identity::Issuers;
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Label};
use inka_core::record::v3::{Part, PartFields, PartRecord};
use inka_core::recording::{PartOperation, Replaced};
use inka_core::records;
use inka_core::storage::{Committed, InMemory, Parent, Range, Step, WorkingTree};

mod common;
use common::format2::Project;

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

/// A project of format 3 with `ARGUMENT`, whose policy `FIRST` is formal as
/// a first version.
fn founded() -> Project {
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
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

fn parent(id: &str, files: &Files) -> Parent {
    Parent {
        id: id.to_owned(),
        files: files.clone(),
        links: BTreeSet::new(),
    }
}

/// What `inka eval` reports of the commit `head`, whose parents are
/// `parents`, with a working tree that holds what `head` holds.
fn one_step(project: &Project, head: &Files, parents: &[(&str, &Files)]) -> Vec<String> {
    let storage = InMemory::new();
    for (path, content) in head {
        storage.put(path.clone(), content.clone());
    }
    storage.set_history(Ok(Committed {
        id: String::new(),
        head: head.clone(),
        links: BTreeSet::new(),
        parents: parents
            .iter()
            .map(|(id, files)| parent(id, files))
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
    let files = |id: &str| {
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
        head: files(last).clone(),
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
                    head: files(id).clone(),
                    links: BTreeSet::new(),
                    parents: parents.iter().map(|id| parent(id, files(id))).collect(),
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
    // Arrange: a formal policy; a commit whose manifest names no policy,
    // and one whose manifest is of format 2; and a commit after each.
    let project = founded();
    let founded = commit(&project);
    let manifest = project.dir.path().join("inka.toml");
    let with = |text: &str| {
        let mut files = founded.clone();
        files.insert(manifest.clone(), text.as_bytes().to_vec());
        files
    };
    let unnamed = with("[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n");
    let format_2 = with(
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\n\
         current = \"M1\"\n\n[values]\nfiles = []\n",
    );

    // Act
    let removed = |commit: &Files| {
        (
            one_step(&project, commit, &[("aaaaaaa", &founded)]),
            one_step(&project, commit, &[("bbbbbbb", commit)]),
        )
    };
    let (of_unnamed, after_unnamed) = removed(&unnamed);
    let (of_format_2, after_format_2) = removed(&format_2);
    let since = over(
        &project,
        &[
            ("aaaaaaa", &founded),
            ("bbbbbbb", &format_2),
            ("ccccccc", &format_2),
        ],
        &[("bbbbbbb", &["aaaaaaa"]), ("ccccccc", &["bbbbbbb"])],
    );

    // Assert
    let said = "inka.toml: HEAD has no policy, and a version of the policy was formal in a \
                parent commit of HEAD: the policy is removed, which fails the check of the step \
                that does it";
    assert_eq!(of_unnamed, [said]);
    assert_eq!(of_format_2, [said]);
    assert_eq!(after_unnamed, [] as [&str; 0]);
    assert_eq!(after_format_2, [] as [&str; 0]);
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
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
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

    // Assert: a range says so. The check of one step leaves it to the
    // evaluation that follows, which names the line.
    assert_eq!(
        since,
        [
            "records: the records of commit bbbbbbb cannot be read, so the versions of the \
             policy they name were not checked against the history"
        ]
    );
    assert_eq!(by_eval, [] as [&str; 0]);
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
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"{file}\"\n"
    )
}

#[test]
fn a_policy_named_through_a_parent_directory_inside_the_project_is_checked_as_any_other() {
    // Arrange: the manifest names the policy file by a path that steps
    // into a directory and back, which the evaluation reads as the file
    // itself. The policy is then restarted.
    let mut project = founded();
    fs::create_dir(project.dir.path().join("sub")).expect("the directory is made");
    fs::write(
        project.dir.path().join("inka.toml"),
        manifest_naming("sub/../project.inkapolicy"),
    )
    .expect("the manifest writes");
    assert_eq!(project.evaluate().policy_not_formal, None);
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
    let restarted = commit(&project);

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

/// A manifest of format 2.
const FORMAT_2: &str = "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\n\
                        current = \"M1\"\n\n[values]\nfiles = []\n";

#[test]
fn what_a_commit_of_format_2_has_under_the_directory_of_the_versions_is_not_held() {
    // Arrange: a project of format 2 with a file and a link under
    // `records/policies/`, which its store does not read; a commit that
    // removes the file; and a working tree without it.
    let project = founded();
    let root = project.dir.path();
    let notes = root.join("records/policies/notes.txt");
    let with: Files = [
        (root.join("inka.toml"), FORMAT_2.as_bytes().to_vec()),
        (root.join("records/alice.jsonl"), b"one\n".to_vec()),
        (notes.clone(), b"notes\n".to_vec()),
    ]
    .into();
    let mut without = with.clone();
    without.remove(&notes);
    let links: BTreeSet<PathBuf> = [
        root.join("records/policies"),
        root.join("records/policies/linked.inkapolicy"),
    ]
    .into();

    // Act
    let since = over(
        &project,
        &[("aaaaaaa", &with), ("bbbbbbb", &without)],
        &[("bbbbbbb", &["aaaaaaa"])],
    );
    let by_eval = one_step(&project, &without, &[("aaaaaaa", &with)]);
    let storage = InMemory::new();
    storage.put(root.join("records/alice.jsonl"), "one\n");
    storage.set_history(Ok(Committed {
        id: String::new(),
        head: with.clone(),
        links: links.clone(),
        parents: vec![Parent {
            id: "aaaaaaa".to_owned(),
            files: with.clone(),
            links,
        }],
    }));
    let in_the_tree = check(root, &storage, Issuers::shipped()).expect("the history is read");

    // Assert: nothing of it is a stored version of the policy.
    assert_eq!(since, [] as [&str; 0]);
    assert_eq!(by_eval, [] as [&str; 0]);
    assert_eq!(in_the_tree, []);
}

#[test]
fn a_stored_version_of_a_parent_of_format_3_is_held_in_a_commit_that_goes_back_to_format_2() {
    // Arrange: a commit that goes back to format 2 and removes a stored
    // version its parent, of format 3, holds.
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
        FORMAT_2.as_bytes().to_vec(),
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
    // restart, since it rests on a version that is formal there.
    assert_eq!(by_carol.policy_hash(), Some(first.to_string().as_str()));
    assert_eq!(project.evaluate().policy_not_formal, None);
    assert_eq!(elsewhere.evaluate().policy_not_formal, None);
    let found = [
        "records/carol.jsonl: line 2, which HEAD adds, is on a part of the policy and names a \
         version that has been replaced in a parent commit of HEAD",
    ];
    assert_eq!(proposal, [] as [&str; 0]);
    assert_eq!(stating_the_first, found);
    assert_eq!(squashed, found);
    assert_eq!(stating_the_second, [] as [&str; 0]);
}

/// A hold of `mallory` on the role `lead` of the second version that
/// names no version, written past the rules of recording.
fn hold_naming_no_version(project: &Project) {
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
        label: Label::Hold,
        comment: Some("not this lead".to_owned()),
        re: None,
        reviewer: "mallory".to_owned(),
        timestamp,
        phase: Some("draft".to_owned()),
        until: None,
        policy_hash: None,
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
fn while_a_hold_keeps_the_policy_from_being_formal_the_version_it_replaced_is_not_replaced() {
    // Arrange: the second version is formal. One step then has a hold on
    // its changed part that names no version, which keeps it from being
    // formal, and a record of alice that names the first version.
    let mut project = founded();
    replace_the_first(&mut project);
    let replaced = commit(&project);
    hold_naming_no_version(&project);
    assert!(project.evaluate().policy_not_formal.is_some());
    accept_under(&mut project, FIRST);
    let held = commit(&project);

    // Act
    let by_eval = one_step(&project, &held, &[("bbbbbbb", &replaced)]);

    // Assert: what the check does not claim. No formal version of the
    // commit rests on the first version, so the line is not failed; the
    // evaluation reports the policy as not accepted.
    assert_eq!(by_eval, [] as [&str; 0]);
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
fn a_formal_version_that_has_not_been_replaced_may_be_put_in_the_file() {
    // Arrange: the merge of two branches that each replaced the first
    // version. A later step puts the policy of the other branch in the
    // file, and has a record under it.
    let (mut ours, _, [_, _, merged]) = merged_with_a_longer_branch();
    write(&ours, &FIRST.replace("{ alice }", "{ frank }"));
    assert_eq!(ours.evaluate().policy_not_formal, None);
    ours.accept("frank", "cell");
    let switched = commit(&ours);

    // Act
    let by_eval = one_step(&ours, &switched, &[("ddddddd", &merged)]);

    // Assert: what the check does not claim. The version is formal in the
    // parent, and no formal version rests on it.
    assert_eq!(by_eval, [] as [&str; 0]);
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

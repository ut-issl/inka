//! The check of the versions of the policy against the history
//! (`docs/en/design/policy-language.md` → Reviewing the policy, the check
//! against the history): a record line a commit adds must not name an older
//! version than the policy of the commit or of its parent, or, on a part,
//! than the one that was formal in the parent; and a step whose policy
//! cannot be reached from the version that was formal in the parent is a
//! restart, which fails that step and no step after it.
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
    write(project, &second());
    project.accept_part("carol", "role:lead");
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
            "records/alice.jsonl: line 1, which HEAD adds, names an older version of the policy \
             than the policy in the file of HEAD and of a parent commit of HEAD: a record \
             names the version it is written under"
        ]
    );
    assert_eq!(
        since,
        [
            "records/alice.jsonl: line 1, which commit ccccccc adds, names an older version of \
             the policy than the policy in the file of commit ccccccc and of its parent commit \
             bbbbbbb: a record names the version it is written under"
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
fn an_acceptance_of_a_part_that_names_a_version_older_than_the_formal_one_fails() {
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
             an older version than the one that was formal in a parent commit of HEAD"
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
             an older version than the one that was formal in a parent commit of HEAD"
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
            Replaced::AsRecorded,
        )
        .expect("the hold is recorded");
    let accept = project.accept_part("erin", "phases");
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
            Replaced::Restart,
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
            "project.inkapolicy: the policy of {commit} cannot be reached from the version that \
             was formal in {parents}: it is a restart of the policy, which fails the check of the \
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
    // formal before it names an older version: alice was the lead there.
    assert_eq!(
        under_the_old,
        [
            "records/alice.jsonl: line 1, which HEAD adds, names an older version of the policy \
             than the policy in the file of HEAD and of a parent commit of HEAD: a record \
             names the version it is written under"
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
    write(&theirs, &FIRST.replace("{ alice }", "{ erin }"));
    theirs.accept_part("carol", "role:lead");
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
    // and is not older than that of the other, which did not replace it.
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
    // merge is older than the formal version of no parent.
    assert_eq!(line.len(), 1, "{line:?}");
    assert!(line[0].starts_with("records/alice.jsonl: line 1, which HEAD adds, names an older"));
    assert_eq!(
        since,
        [
            "records/alice.jsonl: line 1, which commit ccccccc adds, names an older version of \
             the policy than the policy in the file of commit ccccccc and of one of its parent \
             commits bbbbbbb, aaaaaaa: a record names the version it is written under"
        ]
    );
    assert_eq!(policy.len(), 1, "{policy:?}");
    assert!(
        policy[0].starts_with("project.inkapolicy: the policy of HEAD cannot be reached"),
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
fn putting_an_older_version_back_in_the_file_fails_the_step_that_does_it() {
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
    // that policy cannot be reached from the one that was formal.
    assert_eq!(by_eval.len(), 1, "{by_eval:?}");
    assert!(
        by_eval[0].starts_with("project.inkapolicy: the policy of HEAD cannot be reached"),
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

//! Converting the names in a role to accounts
//! (`docs/en/design/policy-language.md` → Names and accounts), against the
//! records of a store: the number of a name is read from the signed records
//! under it, on nodes and on parts of the policy, and a role that was
//! converted is a part to accept again.

use std::fs;

use inka_core::identity::{Device, Issuers, Provider, test_issuer};
use inka_core::policy::accounts::{
    Account, Answer, Outcome, Recorded, Source, Verdict, accounts_under, convert, in_records,
    names_of,
};
use inka_core::policy::review::{Answered, PolicyReview, review};
use inka_core::recording::{PartOperation, Replaced};
use inka_core::review::Operation;
use inka_core::source::{FileId, SourceMap};

mod common;
use common::format2::Project;

/// `root` rests on `cell`, a `#power` node.
const ARGUMENT: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: cell
}

fiat cell #power {
    ```
    the cell
    ```
}
";

/// `carol` is the chief, who accepts every part of the policy, and `alice`
/// and `bob` the leads, who accept the fiats.
const POLICY: &str = "\
role chief { carol }
role lead { alice, bob }
phases { draft, pdr }
current draft

accept policy {
    require: role(chief)
}

accept fiat * {
    require: role(lead)
}
";

/// A project of format 3 with `ARGUMENT` whose policy `POLICY` is formal as
/// a first version.
fn project() -> Project {
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write(&project, POLICY);
    project.found_policy("founder");
    assert_eq!(project.evaluate().policy_not_formal, None);
    project
}

fn write(project: &Project, policy: &str) {
    fs::write(project.dir.path().join("project.inkapolicy"), policy).expect("the policy writes");
}

fn file() -> FileId {
    SourceMap::new().add_file("project.inkapolicy".into(), String::new())
}

/// A device of `reviewer`, whose certificate names `account` at `provider`.
fn device(reviewer: &str, provider: Provider, account: &str) -> Device {
    let key = test_issuer::device_key(4);
    let certificate = test_issuer::Grant {
        reviewer,
        provider,
        account,
        display_name: reviewer,
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::current());
    Device::new(key, certificate, Issuers::shipped(), 0).expect("the device signs")
}

fn account(provider: Provider, number: &str) -> Account {
    Account {
        provider,
        number: number.to_owned(),
    }
}

/// Accepts the node `target` as `reviewer`, signed with `device` when one
/// is given.
fn accept(project: &mut Project, reviewer: &str, device: Option<&Device>, target: &str) {
    let timestamp = project.now();
    let operation = Operation::Accept {
        target: target.to_owned(),
        comment: None,
    };
    project
        .apply_signed(reviewer, device, operation, timestamp)
        .expect("an acceptance");
}

/// Accepts the part `part` of the policy in the file as `reviewer`, signed
/// with `device`, to replace `replaced`.
fn accept_part(
    project: &mut Project,
    reviewer: &str,
    device: &Device,
    part: &str,
    replaced: Replaced,
) {
    let operation = PartOperation::Accept {
        part: part.to_owned(),
        comment: None,
    };
    project
        .apply_on_part_signed(reviewer, Some(device), operation, replaced)
        .expect("a signed acceptance of the part");
}

#[test]
fn the_accounts_under_a_name_are_those_of_its_signed_records_on_nodes_and_on_parts() {
    // Arrange: alice signs on a node, twice; carol on a part of an edited
    // policy, under a Google account; bob records unsigned.
    let mut project = project();
    let first = project.policy_version();
    let alice = device("alice", Provider::GitHub, "583231");
    accept(&mut project, "alice", Some(&alice), "cell");
    accept(&mut project, "alice", Some(&alice), "root");
    accept(&mut project, "bob", None, "cell");
    write(
        &project,
        &POLICY.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );
    let carol = device("carol", Provider::Google, "1234567890");
    accept_part(
        &mut project,
        "carol",
        &carol,
        "phases",
        Replaced::Version(first),
    );

    // Act
    let records = project.all_records();

    // Assert: each account once, the name compared as the counting does.
    let github = account(Provider::GitHub, "583231");
    assert_eq!(
        accounts_under(&records, "alice"),
        std::slice::from_ref(&github)
    );
    assert_eq!(accounts_under(&records, "Alice"), [github]);
    assert_eq!(
        accounts_under(&records, "carol"),
        [account(Provider::Google, "1234567890")]
    );
    assert_eq!(accounts_under(&records, "bob"), []);
    assert_eq!(accounts_under(&records, "founder"), []);
    // The other way round, a record on a part names its account as one on a
    // node does.
    assert_eq!(names_of(&records, "google", "1234567890"), ["carol"]);
    assert_eq!(names_of(&records, "github", "583231"), ["alice"]);
}

#[test]
fn a_name_that_signed_under_two_accounts_has_both() {
    // Arrange: the name `alice` passed from one account to another.
    let mut project = project();
    let before = device("alice", Provider::GitHub, "1");
    let after = device("alice", Provider::GitHub, "2");
    accept(&mut project, "alice", Some(&before), "cell");
    accept(&mut project, "alice", Some(&after), "root");

    // Act
    let actual = accounts_under(&project.all_records(), "alice");

    // Assert
    assert_eq!(
        actual,
        [
            account(Provider::GitHub, "1"),
            account(Provider::GitHub, "2")
        ]
    );
}

#[test]
fn a_converted_role_is_not_formal_until_it_is_accepted_again() {
    // Arrange
    let mut project = project();
    let first = project.policy_version();
    let alice = device("alice", Provider::GitHub, "583231");
    accept(&mut project, "alice", Some(&alice), "cell");
    let records = project.all_records();
    let recorded = in_records(file(), POLICY, &[], &records).expect("the policy parses");

    // Act
    let conversion = convert(file(), POLICY, &[], &recorded, &[]).expect("the policy converts");
    write(&project, conversion.text.as_deref().expect("a new text"));
    let converted = project.evaluate().policy_not_formal;
    project.accept_part("carol", "role:lead", Replaced::Version(first));
    let accepted = project.evaluate().policy_not_formal;

    // Assert: what the records hold of each name, and one member converted.
    assert_eq!(
        recorded,
        [
            Recorded {
                name: "carol".to_owned(),
                accounts: Vec::new()
            },
            Recorded {
                name: "alice".to_owned(),
                accounts: vec![account(Provider::GitHub, "583231")]
            },
            Recorded {
                name: "bob".to_owned(),
                accounts: Vec::new()
            },
        ]
    );
    let outcomes: Vec<bool> = conversion
        .members
        .iter()
        .map(|member| {
            matches!(
                member.outcome,
                Outcome::Converted {
                    source: Source::Records,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(outcomes, [false, true, false]);
    assert_eq!(conversion.changed_roles(), ["lead"]);
    // The conversion wrote no record, and the role is a part that changed.
    let lacking = converted.expect("the converted policy is not formal");
    assert_eq!(lacking.version, project.policy_version().to_string());
    assert_ne!(project.policy_version(), first);
    assert_eq!(accepted, None);
}

/// The members of the one part of `review`, the role `lead`, each on a
/// line: its account, the name of its comment, the names of its records,
/// what the provider said, and the verdict.
fn shown(review: &PolicyReview) -> Vec<String> {
    assert_eq!(review.parts.len(), 1);
    assert_eq!(review.parts[0].part, "role:lead");
    (review.parts[0].members.iter())
        .map(|member| {
            let answer = match &member.answer {
                Answer::NotAsked => "not asked".to_owned(),
                Answer::Named { name } => format!("named {name}"),
                Answer::NoSuchAccount => "no such account".to_owned(),
            };
            let verdict = match member.verdict {
                Verdict::Agrees => "agrees",
                Verdict::Mismatch => "mismatch",
                Verdict::Unknown => "unknown",
            };
            format!(
                "{} // {}: [{}], {answer}: {verdict}",
                member.account(),
                member.comment.as_deref().unwrap_or("-"),
                member.recorded.join(", ")
            )
        })
        .collect()
}

#[test]
fn the_review_of_a_role_says_who_each_account_is_and_marks_a_comment_that_names_another() {
    // Arrange: account 1 signed as `alice`, and as `alice2` after it changed
    // its name; account 2 as `bob`. The lead is rewritten by account: 1 with
    // its name, 2 under a comment that says `erin`, and 9 and a Google
    // account that signed nothing.
    let mut project = project();
    let first = project.policy_version();
    let alice = device("alice", Provider::GitHub, "1");
    let renamed = device("alice2", Provider::GitHub, "1");
    let bob = device("bob", Provider::GitHub, "2");
    accept(&mut project, "alice", Some(&alice), "cell");
    accept(&mut project, "alice2", Some(&renamed), "root");
    accept(&mut project, "bob", Some(&bob), "cell");
    accept(&mut project, "erin", None, "cell");
    write(
        &project,
        &POLICY.replace(
            "role lead { alice, bob }",
            "role lead {\n    // alice\n    id(github:1),\n    // the second lead\n    // erin\n    \
             id(github:2),\n    // dave\n    id(github:9),\n    id(google:7)\n}",
        ),
    );
    let records = project.all_records();

    // Act
    let mut actual = review(
        &project.argument(),
        &records,
        Replaced::Version(first),
        None,
    )
    .expect("the parts are reviewed");
    let offline = actual.clone();
    let asked = actual.asked();
    actual.answered(&[
        Answered {
            number: "1".to_owned(),
            name: Some("alice2".to_owned()),
        },
        Answered {
            number: "2".to_owned(),
            name: Some("bob".to_owned()),
        },
        Answered {
            number: "9".to_owned(),
            name: None,
        },
        // Never read: Google is not asked.
        Answered {
            number: "7".to_owned(),
            name: Some("someone".to_owned()),
        },
    ]);

    // Assert: the one part that changed is the role, with its four members.
    assert_eq!(names_of(&records, "github", "1"), ["alice", "alice2"]);
    assert_eq!(names_of(&records, "google", "1"), [] as [&str; 0]);
    assert_eq!(asked, ["1", "2", "9"]);
    assert_eq!(
        shown(&offline),
        [
            "id(github:1) // alice: [alice, alice2], not asked: agrees",
            "id(github:2) // erin: [bob], not asked: mismatch",
            "id(github:9) // dave: [], not asked: unknown",
            "id(google:7) // -: [], not asked: unknown",
        ]
    );
    assert_eq!(
        shown(&actual),
        [
            "id(github:1) // alice: [alice, alice2], named alice2: agrees",
            "id(github:2) // erin: [bob], named bob: mismatch",
            "id(github:9) // dave: [], no such account: unknown",
            "id(google:7) // -: [], not asked: unknown",
        ]
    );
}

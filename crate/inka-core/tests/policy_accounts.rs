//! Converting the names in a role to accounts
//! (`docs/en/design/policy-language.md` → Names and accounts), against the
//! records of a store: the number of a name is read from the signed records
//! under it, on nodes and on parts of the policy, and a role that was
//! converted is a part to accept again.

use std::fs;

use inka_core::identity::{Device, Issuers, Provider, test_issuer};
use inka_core::policy::accounts::{
    Account, Outcome, Recorded, Source, accounts_under, convert, in_records,
};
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

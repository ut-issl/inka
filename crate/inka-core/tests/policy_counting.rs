//! Counting by the rules of a policy (`docs/en/design/policy-language.md` →
//! Rules, Requirements, Filters, How rules combine): in a project
//! with a policy, the acceptances that count for a node must meet every
//! `accept` or `resolved` rule that applies to it, and blame names each rule
//! that is not met.

use std::fs;

use inka_core::eval::{BlameReason, EvalError, Evaluation, evaluate};
use inka_core::identity::{Device, Issuers, Provider, test_issuer};
use inka_core::record::node::{Frontend, NodeFields, Record};
use inka_core::records;
use inka_core::review::{Operation, QueueState, ReviewQueue, derive_queue};

mod common;
use common::project::{Project, good, reasons};

/// `root` rests on `bus`, which rests on `cell`; `refuted` and `doubt` argue
/// against `root`. `refuted` is a bind whose test fails, so a `resolved`
/// defeats it; `doubt` is a bind whose test is not imported, so only a
/// dismissal does.
const ARGUMENT: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: bus
    defeaters: refuted, doubt
}

structure bus #power {
    ```
    the bus
    ```
    supporters: cell
}

fiat cell #power {
    ```
    the cell
    ```
}

bind refuted {
    ```
    a test shows the contrary
    ```
    test: \"t::fails\"
}

bind doubt {
    ```
    a test may show the contrary
    ```
    test: \"t::absent\"
}
";

/// The roles and phases every policy here declares: `alice` leads the
/// `#power` nodes, and `carol` is the chief.
const DECLARATIONS: &str = "\
role lead for #power { alice }
role chief { carol }
phases { draft, pdr, cdr }
";

/// A project with `ARGUMENT` and the policy of `DECLARATIONS`,
/// `current pdr` and `rules`, its counterclaims registered and their
/// registration holds released.
fn project(rules: &str) -> Project {
    project_declaring(DECLARATIONS, rules)
}

/// As [`project`], with the roles and phases of `declarations` in place of
/// `DECLARATIONS`.
fn project_declaring(declarations: &str, rules: &str) -> Project {
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n[evidence]\n\
         files = [\"evidence.json\"]\n\n[policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    policy_declaring(&project, declarations, "pdr", rules);
    project.found_policy("founder");
    for hold in project
        .apply("erin", Operation::Register)
        .expect("the counterclaims register")
    {
        project.release("erin", &hold);
    }
    project
}

/// Writes the policy of `project`: `DECLARATIONS`, `current`, and `rules`.
fn policy(project: &Project, current: &str, rules: &str) {
    policy_declaring(project, DECLARATIONS, current, rules);
}

/// Writes the policy of `project` with the roles and phases of
/// `declarations` in place of `DECLARATIONS`.
fn policy_declaring(project: &Project, declarations: &str, current: &str, rules: &str) {
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        format!("{declarations}current {current}\n\n{rules}"),
    )
    .expect("the policy writes");
}

/// The phases of `DECLARATIONS` in which a rule on `cell` whose `when` is
/// `when` applies, in their order.
fn phases_in_which_a_rule_applies(when: &str) -> Vec<&'static str> {
    let rules = format!("accept fiat * when {when} {{\n    require: forbidden\n}}\n");
    let mut project = project(&rules);
    project.accept("bob", "cell");
    ["draft", "pdr", "cdr"]
        .into_iter()
        .filter(|current| {
            policy(&project, current, &rules);
            !unmet(&project.evaluate(), "cell").is_empty()
        })
        .collect()
}

/// What blame says of `id`, as rules not met.
fn unmet(evaluation: &Evaluation, id: &str) -> Vec<String> {
    reasons(evaluation, id)
        .into_iter()
        .filter_map(|reason| match reason {
            BlameReason::RuleNotMet { rule } => Some(rule),
            _ => None,
        })
        .collect()
}

/// Whether `id` is in a good state.
fn is_good(evaluation: &Evaluation, id: &str) -> bool {
    good(evaluation).contains(&id)
}

/// `record` as `approver` gives it in `frontend` and `phase`, written past
/// the rules.
fn like(record: &Record, approver: &str, frontend: Frontend, phase: &str) -> NodeFields {
    NodeFields {
        target: record.target().clone(),
        view_hash: record.view_hash(),
        side: record.side(),
        label: record.label(),
        comment: record.comment().map(str::to_owned),
        re: record.re(),
        ancestors: record.ancestors().to_vec(),
        tags: record.tags().to_vec(),
        reviewer: approver.to_owned(),
        timestamp: record.timestamp().clone(),
        phase: Some(phase.to_owned()),
        until: record.until().map(str::to_owned),
        policy_hash: record.policy_hash().map(str::to_owned),
        frontend,
        signature: None,
    }
}

/// The review queue of `reviewer`, read under the policy of `project`.
fn queue(project: &Project, reviewer: Option<&str>) -> ReviewQueue {
    let argument = project.argument();
    let records = records::load(&project.store(), Issuers::shipped()).expect("the store loads");
    derive_queue(
        &argument.view,
        &argument.manifest.phases,
        argument.policy.as_ref(),
        &records,
        &argument.evidence,
        reviewer,
    )
    .expect("the queue derives")
}

fn iwata() -> Device {
    device("iwata", Provider::GitHub, "1001")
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

/// Accepts `target` for the reviewer of `device`, signed with it.
fn accept_signed(project: &mut Project, device: &Device, target: &str) {
    let reviewer = device.signer().reviewer().to_owned();
    let timestamp = project.now();
    project
        .apply_signed(
            &reviewer,
            Some(device),
            Operation::Accept {
                target: target.to_owned(),
                comment: None,
                until: None,
            },
            timestamp,
        )
        .expect("a signed acceptance");
}

/// The roles of the tests of members named by `id(...)`: the lead is the
/// account 1001 of GitHub.
const BY_ACCOUNT: &str = "\
role lead for #power { id(github:1001) }
phases { draft, pdr, cdr }
";

#[test]
fn a_member_named_by_id_is_matched_by_a_signed_record_of_that_account() {
    // Arrange
    let rules = "accept fiat * {\n    require: role(lead)\n}\n";
    let mut project = project_declaring(BY_ACCOUNT, rules);

    // Act: `iwata` accepts unsigned, then signed under another account of
    // GitHub, then under the same number at Google, and last under the
    // account the role names.
    project.accept("iwata", "cell");
    let unsigned = project.evaluate();
    accept_signed(
        &mut project,
        &device("iwata", Provider::GitHub, "2002"),
        "cell",
    );
    let another_number = project.evaluate();
    accept_signed(
        &mut project,
        &device("iwata", Provider::Google, "1001"),
        "cell",
    );
    let another_provider = project.evaluate();
    accept_signed(&mut project, &iwata(), "cell");
    let the_account = project.evaluate();

    // Assert
    assert_eq!(unmet(&unsigned, "cell"), ["accept fiat *"]);
    assert_eq!(unmet(&another_number, "cell"), ["accept fiat *"]);
    assert_eq!(unmet(&another_provider, "cell"), ["accept fiat *"]);
    assert!(is_good(&the_account, "cell"));
}

#[test]
fn a_member_named_by_id_is_matched_under_whatever_name_the_account_signs() {
    // Arrange
    let rules = "accept fiat * {\n    require: role(lead)\n}\n";
    let mut project = project_declaring(BY_ACCOUNT, rules);

    // Act: the account has changed its login name.
    accept_signed(
        &mut project,
        &device("renamed", Provider::GitHub, "1001"),
        "cell",
    );

    // Assert
    assert!(is_good(&project.evaluate(), "cell"));
}

#[test]
fn an_account_that_signs_under_two_names_holds_a_role_once() {
    // Arrange: two of the lead are asked for, and the role names two
    // accounts.
    let declarations = "\
role lead for #power { id(github:1001), id(github:2002) }
phases { draft, pdr, cdr }
";
    let rules = "accept fiat * {\n    require: role(lead, 2)\n}\n";
    let mut project = project_declaring(declarations, rules);

    // Act: one account accepts under two names, then the other accepts.
    accept_signed(&mut project, &iwata(), "cell");
    accept_signed(
        &mut project,
        &device("renamed", Provider::GitHub, "1001"),
        "cell",
    );
    let one_account = project.evaluate();
    accept_signed(
        &mut project,
        &device("sato", Provider::GitHub, "2002"),
        "cell",
    );
    let two_accounts = project.evaluate();

    // Assert
    assert_eq!(unmet(&one_account, "cell"), ["accept fiat *"]);
    assert!(is_good(&two_accounts, "cell"));
}

#[test]
fn an_account_named_by_id_and_by_its_name_holds_a_role_once() {
    // Arrange: the role names `iwata` and the account `iwata` signs with.
    let declarations = "\
role lead for #power { iwata, id(github:1001) }
phases { draft, pdr, cdr }
";
    let rules = "accept fiat * {\n    require: role(lead, 2)\n}\n";
    let mut project = project_declaring(declarations, rules);

    // Act: the account accepts, then someone gives the name unsigned.
    accept_signed(&mut project, &iwata(), "cell");
    let signed_alone = project.evaluate();
    project.accept("iwata", "cell");
    let with_the_name_unsigned = project.evaluate();

    // Assert: an unsigned record under the name is another reviewer, as the
    // counting tells reviewers apart.
    assert_eq!(unmet(&signed_alone, "cell"), ["accept fiat *"]);
    assert!(is_good(&with_the_name_unsigned, "cell"));
}

#[test]
fn a_record_by_account_never_takes_away_reviewers_who_hold_the_role_by_name() {
    // Arrange: the lead is `alice` and `bob`, and one account signs an
    // acceptance under each name, which the counting tells apart.
    let by_name = "\
role lead for #power { alice, bob }
phases { draft, pdr, cdr }
";
    let rules = "accept fiat * {\n    require: role(lead, 2)\n}\n";
    let mut project = project_declaring(by_name, rules);
    let first = project.policy_version();
    accept_signed(
        &mut project,
        &device("alice", Provider::GitHub, "1001"),
        "cell",
    );
    accept_signed(
        &mut project,
        &device("bob", Provider::GitHub, "1001"),
        "cell",
    );
    let two_names = project.evaluate();

    // Act: the next version names the lead by account, and the account
    // accepts again under a third name.
    policy_declaring(
        &project,
        "role lead for #power { id(github:1001), id(github:2002) }\n\
         phases { draft, pdr, cdr }\n",
        "pdr",
        rules,
    );
    project.adopt_policy("founder", first);
    accept_signed(
        &mut project,
        &device("carol", Provider::GitHub, "1001"),
        "cell",
    );
    let with_the_account = project.evaluate();

    // Assert: adding a record does not undo a requirement that was met.
    assert!(is_good(&two_names, "cell"));
    assert!(is_good(&with_the_account, "cell"));
}

#[test]
fn including_an_id_is_met_by_a_signed_record_of_that_account() {
    // Arrange
    let rules = "accept fiat * {\n    require: including(id(github:1001))\n}\n";
    let mut project = project(rules);

    // Act
    project.accept("iwata", "cell");
    let unsigned = project.evaluate();
    accept_signed(&mut project, &iwata(), "cell");
    let signed = project.evaluate();

    // Assert
    assert_eq!(unmet(&unsigned, "cell"), ["accept fiat *"]);
    assert!(is_good(&signed, "cell"));
}

#[test]
fn a_role_in_charge_of_a_tag_is_held_by_the_account_its_id_names() {
    // Arrange
    let rules = "accept fiat * {\n    require: owner(node)\n}\n";
    let mut project = project_declaring(BY_ACCOUNT, rules);

    // Act
    project.accept("iwata", "cell");
    let unsigned = project.evaluate();
    accept_signed(&mut project, &iwata(), "cell");
    let signed = project.evaluate();

    // Assert
    assert_eq!(unmet(&unsigned, "cell"), ["accept fiat *"]);
    assert!(is_good(&signed, "cell"));
}

#[test]
fn any_n_is_met_by_n_reviewers_and_not_by_fewer() {
    // Arrange
    let mut project = project("accept * #power {\n    require: any(2)\n}\n");
    project.accept("bob", "cell");
    let one = project.evaluate();

    // Act
    project.accept("dave", "cell");
    let two = project.evaluate();

    // Assert: blame names the rule by its heading.
    assert!(!is_good(&one, "cell"));
    assert_eq!(unmet(&one, "cell"), ["accept * #power"]);
    assert!(is_good(&two, "cell"));
    assert_eq!(reasons(&two, "cell"), []);
}

#[test]
fn the_same_reviewer_twice_is_one_reviewer() {
    // Arrange: `bob` accepts, then accepts again under another spelling of
    // the same name, with a comment as a second record asks.
    let mut project = project("accept * #power {\n    require: any(2)\n}\n");
    project.accept("bob", "cell");
    project.record(
        "BOB",
        Operation::Accept {
            target: "cell".to_owned(),
            comment: Some("again".to_owned()),
            until: None,
        },
    );

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "cell"), ["accept * #power"]);
}

#[test]
fn role_is_met_by_a_member_and_not_by_anyone_else() {
    // Arrange
    let mut project = project("accept fiat * {\n    require: role(lead)\n}\n");
    project.accept("bob", "cell");
    let by_bob = project.evaluate();

    // Act
    project.accept("alice", "cell");
    let by_alice = project.evaluate();

    // Assert
    assert_eq!(unmet(&by_bob, "cell"), ["accept fiat *"]);
    assert!(is_good(&by_alice, "cell"));
}

#[test]
fn role_with_a_count_asks_for_that_many_members() {
    // Arrange: the chief alone is one member of `chief`.
    let mut project = project("accept fiat * {\n    require: role(chief, 2)\n}\n");
    project.accept("carol", "cell");

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn role_with_a_count_is_met_by_that_many_members() {
    // Arrange: `chief` has two members, and one of them has accepted.
    let rules = "accept fiat * {\n    require: role(chief, 2)\n}\n";
    let mut project = project(rules);
    let founded = project.policy_version();
    policy_declaring(
        &project,
        "role chief { carol, dave }\nphases { draft, pdr, cdr }\n",
        "pdr",
        rules,
    );
    // The roles of a record are those of a formal version.
    project.adopt_policy("founder", founded);
    project.accept("carol", "cell");
    let by_one = project.evaluate();

    // Act
    project.accept("dave", "cell");
    let by_two = project.evaluate();

    // Assert
    assert_eq!(unmet(&by_one, "cell"), ["accept fiat *"]);
    assert!(is_good(&by_two, "cell"));
    assert_eq!(reasons(&by_two, "cell"), []);
}

#[test]
fn including_is_met_when_the_member_is_among_the_reviewers() {
    // Arrange
    let mut project = project("accept fiat * {\n    require: including(carol)\n}\n");
    project.accept("bob", "cell");
    let without = project.evaluate();

    // Act
    project.accept("carol", "cell");
    let with = project.evaluate();

    // Assert
    assert_eq!(unmet(&without, "cell"), ["accept fiat *"]);
    assert!(is_good(&with, "cell"));
}

#[test]
fn owner_of_a_node_is_met_by_a_role_in_charge_of_a_tag_it_carries() {
    // Arrange: `lead` is in charge of `#power`, which `cell` carries and
    // `refuted`'s resolved has nothing to do with.
    let mut project = project("accept fiat * {\n    require: owner(node)\n}\n");
    project.accept("carol", "cell");
    let by_the_chief = project.evaluate();

    // Act
    project.accept("alice", "cell");
    let by_the_lead = project.evaluate();

    // Assert
    assert_eq!(unmet(&by_the_chief, "cell"), ["accept fiat *"]);
    assert!(is_good(&by_the_lead, "cell"));
}

#[test]
fn owner_of_a_node_is_not_met_on_a_node_whose_tags_no_role_is_in_charge_of() {
    // Arrange: `root` carries no tag.
    let mut project = project("accept objective * {\n    require: owner(node)\n}\n");
    for id in ["cell", "bus", "root"] {
        project.accept("alice", id);
    }

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "root"), ["accept objective *"]);
}

#[test]
fn forbidden_is_never_met() {
    // Arrange
    let mut project = project("accept fiat * {\n    require: forbidden\n}\n");
    for reviewer in ["alice", "bob", "carol"] {
        project.accept(reviewer, "cell");
    }

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn and_and_or_combine_and_one_reviewer_may_meet_several_predicates() {
    // Arrange: `alice` is a lead and one of the two reviewers; `carol`
    // meets the other side of the `or` on her own.
    let mut project = project(
        "accept fiat * {\n    require: any(2) and role(lead)\n}\n\n\
         accept structure * {\n    require: role(lead) or role(chief)\n}\n",
    );
    project.accept("alice", "cell");
    project.accept("bob", "cell");
    project.accept("carol", "bus");

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(reasons(&evaluation, "cell"), []);
    assert_eq!(reasons(&evaluation, "bus"), []);
}

#[test]
fn and_is_not_met_while_its_first_operand_is_not() {
    // Arrange: the lead accepts alone, so `role(lead)` is met and `any(2)`
    // is not.
    let mut project = project("accept fiat * {\n    require: any(2) and role(lead)\n}\n");
    project.accept("alice", "cell");

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn and_is_not_met_while_its_second_operand_is_not() {
    // Arrange: two reviewers accept and neither is a lead, so `any(2)` is
    // met and `role(lead)` is not.
    let mut project = project("accept fiat * {\n    require: any(2) and role(lead)\n}\n");
    project.accept("bob", "cell");
    project.accept("dave", "cell");

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn or_is_not_met_while_none_of_its_operands_is() {
    // Arrange: `bob` is neither a lead nor the chief.
    let mut project = project("accept fiat * {\n    require: role(lead) or role(chief)\n}\n");
    project.accept("bob", "cell");

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn every_rule_that_matches_a_node_applies_and_blame_names_each_one_not_met() {
    // Arrange: `cell` is a `#power` fiat; three rules select it, and one
    // of them is met.
    let mut project = project(
        "accept * #power {\n    require: any(1)\n}\n\n\
         accept fiat * {\n    require: role(chief)\n}\n\n\
         accept * {\n    require: any(2)\n}\n",
    );
    project.accept("alice", "cell");
    let by_one = project.evaluate();

    // Act
    project.accept("carol", "cell");
    let by_two = project.evaluate();

    // Assert: in the order of the file; once both are given, every rule is
    // met.
    assert_eq!(unmet(&by_one, "cell"), ["accept fiat *", "accept *"]);
    assert!(is_good(&by_two, "cell"));
}

#[test]
fn a_node_no_rule_matches_needs_one_acceptance_of_anyone() {
    // Arrange: the rule selects `#power` nodes only.
    let mut project = project("accept * #power {\n    require: forbidden\n}\n");
    project.accept("bob", "refuted");

    // Act
    let evaluation = project.evaluate();

    // Assert: `refuted` is on the con side and no `resolved` rule selects
    // it, so one resolved defeats it.
    assert!(is_good(&evaluation, "refuted"));
}

#[test]
fn an_id_after_except_is_outside_the_rule() {
    // Arrange
    let mut project = project("accept * #power except cell {\n    require: forbidden\n}\n");
    project.accept("bob", "cell");
    project.accept("bob", "bus");

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert!(is_good(&evaluation, "cell"));
    assert_eq!(unmet(&evaluation, "bus"), ["accept * #power except cell"]);
}

/// A project whose nodes are in namespaces: `root` and `power`
/// at the root, `power::bus` and `power::panel` under `power`,
/// `power::heritage::cell` and `power::heritage::old::tab` nested under it,
/// and `powerful::motor` under a namespace whose name starts as `power`
/// does. Its policy is that of `DECLARATIONS`, `current pdr` and `rules`.
fn namespaced_project(rules: &str) -> Project {
    let fiat = |id: &str| format!("fiat {id} {{\n    ```\n    {id}\n    ```\n}}\n");
    let mut project = Project::new(&[
        "objective root {\n    ```\n    the claim\n    ```\n    \
         supporters: power::bus, powerful::motor, power\n}\n\n"
            .to_owned(),
        fiat("power"),
    ]);
    let argument = project.dir.path().join("argument");
    let files = [
        (
            "power",
            "structure bus {\n    ```\n    the bus\n    ```\n    \
             supporters: panel, power::heritage::cell\n}\n\n"
                .to_owned()
                + &fiat("panel"),
        ),
        (
            "power/heritage",
            "structure cell {\n    ```\n    the cell\n    ```\n    \
             supporters: power::heritage::old::tab\n}\n"
                .to_owned(),
        ),
        ("power/heritage/old", fiat("tab")),
        ("powerful", fiat("motor")),
    ];
    for (directory, text) in files {
        fs::create_dir_all(argument.join(directory)).expect("the directory creates");
        fs::write(argument.join(directory).join("a.inka"), text).expect("the argument writes");
    }
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n[evidence]\n\
         files = [\"evidence.json\"]\n\n[policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    policy(&project, "pdr", rules);
    project.found_policy("founder");
    project
}

/// The ids of the nodes of `project` that `rule`, which no one can meet,
/// applies to: `bob` accepts every node, and blame names the rule on those.
fn nodes_under_the_rule(project: &mut Project, rule: &str) -> Vec<String> {
    project.accept_all("bob");
    let evaluation = project.evaluate();
    let mut ids: Vec<String> = project
        .argument()
        .view
        .nodes
        .iter()
        .map(|node| node.id.clone())
        .filter(|id| unmet(&evaluation, id) == [rule])
        .collect();
    ids.sort_unstable();
    ids
}

#[test]
fn a_rule_on_a_namespace_applies_to_every_node_under_it_and_to_no_other() {
    // Arrange
    let mut project = namespaced_project("accept power::* {\n    require: forbidden\n}\n");

    // Act
    let under = nodes_under_the_rule(&mut project, "accept power::*");

    // Assert: nested ones included; not the node `power` at the root, nor
    // `powerful::motor`, which one acceptance is enough for.
    assert_eq!(
        under,
        [
            "power::bus",
            "power::heritage::cell",
            "power::heritage::old::tab",
            "power::panel"
        ]
    );
    let evaluation = project.evaluate();
    assert!(is_good(&evaluation, "power"));
    assert!(is_good(&evaluation, "powerful::motor"));
}

#[test]
fn a_namespace_after_except_is_outside_the_rule() {
    // Arrange
    let mut project = namespaced_project(
        "accept power::* except power::heritage::* {\n    require: forbidden\n}\n",
    );

    // Act
    let under = nodes_under_the_rule(&mut project, "accept power::* except power::heritage::*");

    // Assert: the nodes under `power::heritage`, nested ones included, are
    // taken out, and one acceptance is enough for them.
    assert_eq!(under, ["power::bus", "power::panel"]);
    let evaluation = project.evaluate();
    assert!(is_good(&evaluation, "power::heritage::cell"));
    assert!(is_good(&evaluation, "power::heritage::old::tab"));
}

#[test]
fn a_namespace_after_except_narrows_a_rule_on_every_node() {
    // Arrange
    let mut project = namespaced_project(
        "accept fiat * except power::heritage::* {\n    require: forbidden\n}\n",
    );

    // Act
    let under = nodes_under_the_rule(&mut project, "accept fiat * except power::heritage::*");

    // Assert: of the fiats, `power::heritage::old::tab` is the one taken out.
    assert_eq!(under, ["power", "power::panel", "powerful::motor"]);
}

#[test]
fn a_rule_applies_only_while_its_when_holds() {
    // Arrange: from CDR on, no fiat is accepted.
    let rules = "accept fiat * when phase >= cdr {\n    require: forbidden\n}\n";
    let mut project = project(rules);
    project.accept("bob", "cell");
    let before = project.evaluate();

    // Act
    policy(&project, "cdr", rules);
    let from_cdr = project.evaluate();

    // Assert
    assert!(is_good(&before, "cell"));
    assert_eq!(
        unmet(&from_cdr, "cell"),
        ["accept fiat * when phase >= cdr"]
    );
}

#[test]
fn when_less_holds_before_the_phase_and_not_in_it() {
    // Act
    let applies = phases_in_which_a_rule_applies("phase < pdr");

    // Assert
    assert_eq!(applies, ["draft"]);
}

#[test]
fn when_less_or_equal_holds_in_the_phase_and_not_after_it() {
    // Act
    let applies = phases_in_which_a_rule_applies("phase <= pdr");

    // Assert
    assert_eq!(applies, ["draft", "pdr"]);
}

#[test]
fn when_equal_holds_in_the_phase_and_in_no_other() {
    // Act
    let applies = phases_in_which_a_rule_applies("phase == pdr");

    // Assert
    assert_eq!(applies, ["pdr"]);
}

#[test]
fn when_greater_holds_after_the_phase_and_not_in_it() {
    // Act
    let applies = phases_in_which_a_rule_applies("phase > pdr");

    // Assert
    assert_eq!(applies, ["cdr"]);
}

#[test]
fn a_resolved_rule_applies_to_the_con_side_and_an_accept_rule_does_not() {
    // Arrange
    let mut project = project(
        "accept * {\n    require: forbidden\n}\n\n\
         resolved * {\n    require: role(chief)\n}\n",
    );
    project.accept("bob", "refuted");
    let by_bob = project.evaluate();

    // Act
    project.accept("carol", "refuted");
    let by_the_chief = project.evaluate();

    // Assert: `accept *` never speaks of `refuted`.
    assert_eq!(unmet(&by_bob, "refuted"), ["resolved *"]);
    assert!(is_good(&by_the_chief, "refuted"));
}

#[test]
fn a_dismissal_counts_under_a_resolved_rule_as_a_resolved_does() {
    // Arrange
    let mut project = project("resolved * {\n    require: any(2)\n}\n");
    let dismiss = |project: &mut Project, reviewer: &str| {
        project.record(
            reviewer,
            Operation::Dismiss {
                target: "doubt".to_owned(),
                comment: Some("the test cannot be run".to_owned()),
                until: None,
            },
        );
    };
    dismiss(&mut project, "bob");
    let one = project.evaluate();

    // Act
    dismiss(&mut project, "dave");
    let two = project.evaluate();

    // Assert: the rule is named before the evidence that is not there.
    assert_eq!(
        reasons(&one, "doubt"),
        [
            BlameReason::RuleNotMet {
                rule: "resolved *".to_owned()
            },
            BlameReason::MissingEvidence {
                target: "t::absent".to_owned()
            },
        ]
    );
    assert!(is_good(&two, "doubt"));
}

#[test]
fn fresh_keeps_the_records_made_in_the_current_phase() {
    // Arrange
    let rules = "accept fiat * {\n    require: any(1)\n    only: fresh\n}\n";
    let mut project = project(rules);
    project.accept("bob", "cell");
    let in_the_phase = project.evaluate();

    // Act: the phase advances.
    policy(&project, "cdr", rules);
    let after = project.evaluate();

    // Assert
    assert!(is_good(&in_the_phase, "cell"));
    assert_eq!(unmet(&after, "cell"), ["accept fiat *"]);
}

#[test]
fn fresh_of_a_phase_keeps_the_records_made_in_it_or_later() {
    // Arrange: accepted at PDR; the project is at CDR.
    let mut project = project("");
    project.accept("bob", "cell");
    let keeps_pdr = "accept fiat * {\n    require: any(1)\n    only: fresh(pdr)\n}\n";
    let keeps_only_cdr = "accept fiat * {\n    require: any(1)\n    only: fresh(cdr)\n}\n";

    // Act
    policy(&project, "cdr", keeps_pdr);
    let kept = project.evaluate();
    policy(&project, "cdr", keeps_only_cdr);
    let left_out = project.evaluate();

    // Assert
    assert!(is_good(&kept, "cell"));
    assert_eq!(unmet(&left_out, "cell"), ["accept fiat *"]);
}

#[test]
fn fresh_of_a_phase_leaves_out_a_record_whose_phase_is_no_longer_listed() {
    // Arrange: accepted at PDR; the rule keeps what is given from the first
    // phase on, which is every record whose phase the order lists.
    let rules = "accept fiat * {\n    require: any(1)\n    only: fresh(draft)\n}\n";
    let mut project = project(rules);
    project.accept("bob", "cell");
    let listed = project.evaluate();

    // Act: the policy takes `pdr` out of its phases.
    policy_declaring(&project, "phases { draft, cdr }\n", "cdr", rules);
    let removed = project.evaluate();

    // Assert
    assert!(is_good(&listed, "cell"));
    assert_eq!(unmet(&removed, "cell"), ["accept fiat *"]);
}

/// Writes a policy of `project` that declares no phases: the roles of
/// `DECLARATIONS`, and `rules`. A record made under it names no phase.
fn policy_without_phases(project: &Project, rules: &str) {
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        format!("role lead for #power {{ alice }}\nrole chief {{ carol }}\n\n{rules}"),
    )
    .expect("the policy writes");
}

#[test]
fn fresh_and_fresh_of_a_phase_leave_out_a_record_made_before_the_policy_had_phases() {
    // Arrange: accepted while the policy declares no phases, so the record
    // names none; any acceptance meets the rule then.
    let any = "accept fiat * {\n    require: any(1)\n}\n";
    let mut project = project(any);
    policy_without_phases(&project, any);
    let record = project.accept("bob", "cell");
    let without_phases = project.evaluate();

    // Act: the policy gets its phases, and a rule that keeps the records of
    // the current phase, or those from the first phase on.
    let fresh = "accept fiat * {\n    require: any(1)\n    only: fresh\n}\n";
    let from_the_first = "accept fiat * {\n    require: any(1)\n    only: fresh(draft)\n}\n";
    policy(&project, "pdr", fresh);
    let in_a_phase = project.evaluate();
    policy(&project, "pdr", from_the_first);
    let from_a_phase = project.evaluate();

    // Assert: a record that names no phase was made in none of them.
    assert_eq!(record.phase(), None);
    assert!(is_good(&without_phases, "cell"));
    assert_eq!(unmet(&in_a_phase, "cell"), ["accept fiat *"]);
    assert_eq!(unmet(&from_a_phase, "cell"), ["accept fiat *"]);
}

#[test]
fn fresh_keeps_no_record_while_neither_the_record_nor_the_policy_names_a_phase() {
    // Arrange: a policy without phases, whose rule keeps the records of the
    // current phase; there is none.
    let fresh = "accept fiat * {\n    require: any(1)\n    only: fresh\n}\n";
    let mut project = project("");
    policy_without_phases(&project, fresh);

    // Act
    let record = project.accept("bob", "cell");
    let evaluation = project.evaluate();

    // Assert: no phase on either side is not the same phase.
    assert_eq!(record.phase(), None);
    assert_eq!(unmet(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn frontend_keeps_the_records_made_in_a_front_end_it_lists() {
    // Arrange: `bob` accepts in `inka review`.
    let mut project =
        project("accept fiat * {\n    require: any(1)\n    only: frontend(browser, serve)\n}\n");
    let in_review = project.accept("bob", "cell");
    let left_out = project.evaluate();

    // Act: `dave` accepts in the browser.
    project.append(like(&in_review, "dave", Frontend::Browser, "pdr"));
    let kept = project.evaluate();

    // Assert
    assert_eq!(unmet(&left_out, "cell"), ["accept fiat *"]);
    assert!(is_good(&kept, "cell"));
}

#[test]
fn signed_keeps_the_records_whose_signature_is_verified() {
    // Arrange
    let mut project = project("accept fiat * {\n    require: any(1)\n    only: signed\n}\n");
    project.accept("bob", "cell");
    let unsigned = project.evaluate();

    // Act
    let device = iwata();
    project
        .apply_signed(
            "iwata",
            Some(&device),
            Operation::Accept {
                target: "cell".to_owned(),
                comment: None,
                until: None,
            },
            "2026-12-07T09:00:00Z".parse().expect("a valid timestamp"),
        )
        .expect("a signed acceptance");
    let signed = project.evaluate();

    // Assert
    assert_eq!(unmet(&unsigned, "cell"), ["accept fiat *"]);
    assert!(is_good(&signed, "cell"));
}

#[test]
fn signed_on_a_resolved_rule_leaves_out_an_unsigned_resolved() {
    // Arrange
    let mut project = project("resolved * {\n    require: any(1)\n    only: signed\n}\n");
    project.accept("bob", "refuted");
    let unsigned = project.evaluate();

    // Act
    let device = iwata();
    project
        .apply_signed(
            "iwata",
            Some(&device),
            Operation::Accept {
                target: "refuted".to_owned(),
                comment: None,
                until: None,
            },
            "2026-12-07T09:00:00Z".parse().expect("a valid timestamp"),
        )
        .expect("a signed resolved");
    let signed = project.evaluate();

    // Assert
    assert_eq!(unmet(&unsigned, "refuted"), ["resolved *"]);
    assert!(is_good(&signed, "refuted"));
}

#[test]
fn the_requirement_is_asked_of_the_reviewers_the_filters_keep() {
    // Arrange: the lead accepts in `inka review`, which the rule leaves
    // out; someone else accepts in the browser.
    let mut project =
        project("accept fiat * {\n    require: role(lead)\n    only: frontend(browser)\n}\n");
    let by_alice = project.accept("alice", "cell");
    project.append(like(&by_alice, "bob", Frontend::Browser, "pdr"));

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(unmet(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn holds_until_and_evidence_are_the_same_with_and_without_a_policy() {
    // Arrange: a hold on `bus`, the evidence of `doubt` not imported and
    // that of `refuted` failing, `cell` due by PDR at CDR, and every node
    // accepted. The rules ask for what is given.
    let argument = ARGUMENT.replace(
        "    the cell\n    ```\n",
        "    the cell\n    ```\n    until: pdr\n",
    );
    let mut project = project("accept * {\n    require: any(1)\n}\n");
    project.write(&[argument]);
    for id in ["cell", "bus", "root", "refuted"] {
        let _ = project.apply(
            "bob",
            Operation::Accept {
                target: id.to_owned(),
                comment: None,
                until: None,
            },
        );
    }
    project.hold("dave", "bus", "the bus is not sized");
    policy(&project, "cdr", "accept * {\n    require: any(1)\n}\n");
    let mut with_a_policy = project.evaluate();

    // Act: the same project, its policy without rules.
    policy(&project, "cdr", "");
    let mut without_rules = project.evaluate();

    // Assert: neither edit of the policy is accepted, and each evaluation
    // says so of its own version; what they say of the nodes is compared.
    for evaluation in [&mut with_a_policy, &mut without_rules] {
        assert!(evaluation.policy_not_formal.take().is_some());
    }
    assert_eq!(with_a_policy, without_rules);
    assert!(
        reasons(&with_a_policy, "cell").contains(&BlameReason::UntilExpired {
            until: "pdr".to_owned()
        })
    );
    assert!(
        reasons(&with_a_policy, "bus")
            .iter()
            .any(|reason| matches!(reason, BlameReason::OnHold { .. }))
    );
}

#[test]
fn a_target_whose_rules_are_not_met_waits_for_the_others_in_the_queue() {
    // Arrange
    let mut project = project("accept fiat * {\n    require: any(2)\n}\n");
    project.accept("bob", "cell");

    // Act
    let for_bob = queue(&project, Some("bob"));
    let for_dave = queue(&project, Some("dave"));
    let for_no_one = queue(&project, None);

    // Assert: it stays with whoever has not accepted it, and leaves the
    // queue of the one who has.
    let state = |queue: &ReviewQueue| {
        queue
            .items
            .iter()
            .find(|item| item.id == "cell")
            .map(|item| item.state.clone())
    };
    assert_eq!(state(&for_bob), None);
    assert!(matches!(
        state(&for_dave),
        Some(QueueState::AcceptedByOthers { .. })
    ));
    assert!(matches!(
        state(&for_no_one),
        Some(QueueState::AcceptedByOthers { .. })
    ));
}

#[test]
fn a_reviewer_whose_acceptance_a_rule_leaves_out_is_still_asked() {
    // Arrange: `bob` accepted at PDR; the rule keeps what is given at CDR.
    let rules = "accept fiat * {\n    require: any(1)\n    only: fresh\n}\n";
    let mut project = project(rules);
    project.accept("bob", "cell");
    policy(&project, "cdr", rules);

    // Act
    let for_bob = queue(&project, Some("bob"));

    // Assert
    assert!(for_bob.items.iter().any(|item| item.id == "cell"));
}

#[test]
fn a_rule_that_names_a_phase_the_policy_does_not_list_stops_the_evaluation() {
    // Arrange: the rule is written once the counterclaims are registered,
    // which a policy that does not read would refuse too.
    let project = project("");
    policy(
        &project,
        "pdr",
        "accept * {\n    require: any(1)\n    only: fresh(flight)\n}\n",
    );
    let argument = project.argument();
    let records = records::load(&project.store(), Issuers::shipped()).expect("the store loads");

    // Act
    let result = evaluate(
        &argument.view,
        &argument.manifest.phases,
        argument.policy.as_ref(),
        &records,
        &argument.evidence,
    );

    // Assert
    assert_eq!(
        result.expect_err("the phase is unknown"),
        EvalError::UnknownPolicyPhase {
            phase: "flight".to_owned()
        }
    );
}

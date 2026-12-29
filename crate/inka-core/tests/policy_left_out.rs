//! The records the filters of a policy leave out
//! (`docs/en/design/policy-language.md` → Filters, Holds): each acceptance,
//! release and hold that a rule's `only:` leaves out of what counts under
//! it is listed by the evaluation, with the rule and the filters it does not
//! pass, so that none is dropped silently.

use std::fs;

use inka_core::counting::LeftOut;
use inka_core::eval::{Evaluation, LeftOutRecord};
use inka_core::record::node::Label;

mod common;
use common::project::Project;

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

/// The roles and phases every policy here declares.
const DECLARATIONS: &str = "\
role lead for #power { alice }
phases { draft, pdr }
current pdr
";

/// `root` rests on `cell` and `twin`, `#power` fiats that say the same
/// thing.
const TWINS: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: cell, twin
}

fiat cell #power {
    ```
    the cell
    ```
}

fiat twin #power {
    ```
    the cell
    ```
}
";

/// A project with `ARGUMENT` and the policy of `DECLARATIONS`
/// and `rules`, every node accepted by `bob` in `inka review`.
fn accepted(rules: &str) -> Project {
    let mut project = under(ARGUMENT, rules);
    project.accept_all("bob");
    project
}

/// A project with `argument` and the policy of `DECLARATIONS`
/// and `rules`, with no record yet.
fn under(argument: &str, rules: &str) -> Project {
    let project = Project::new(&[argument.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        format!("{DECLARATIONS}\n{rules}"),
    )
    .expect("the policy writes");
    project
}

fn rule(heading: &str, filters: &[&str]) -> LeftOut {
    LeftOut {
        rule: heading.to_owned(),
        filters: filters.iter().map(|&filter| filter.to_owned()).collect(),
    }
}

/// Each record left out, as `(label, reviewer, node, hold)`.
fn listed(evaluation: &Evaluation) -> Vec<(Label, &str, Option<&str>, Option<&str>)> {
    evaluation
        .left_out
        .iter()
        .map(|record| {
            (
                record.label,
                record.by.reviewer.as_str(),
                record.node.as_deref(),
                record.hold.as_deref(),
            )
        })
        .collect()
}

#[test]
fn an_acceptance_a_rule_leaves_out_is_listed_with_the_rule_and_the_filters() {
    // Arrange: `bob` accepted in `inka review`, which the rule on fiats
    // leaves out.
    let project =
        accepted("accept fiat * {\n    require: any(1)\n    only: frontend(browser), signed\n}\n");

    // Act
    let evaluation = project.evaluate();

    // Assert: the acceptance of `cell` alone, the objective being selected
    // by no rule with filters.
    assert_eq!(
        listed(&evaluation),
        [(Label::Accept, "bob", Some("cell"), None)]
    );
    let record = &evaluation.left_out[0];
    assert_eq!(record.target, "fiat:cell");
    assert_eq!(
        record.rules,
        [rule("accept fiat *", &["frontend(browser)", "signed"])]
    );
}

#[test]
fn an_acceptance_is_listed_with_only_the_rules_that_leave_it_out() {
    // Arrange: one rule keeps the acceptance of `bob`, another does not.
    let project = accepted(
        "accept * {\n    require: any(1)\n}\n\n\
         accept fiat * {\n    require: any(1)\n    only: signed\n}\n",
    );

    // Act
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(
        evaluation
            .left_out
            .iter()
            .map(|record| record.rules.clone())
            .collect::<Vec<_>>(),
        [vec![rule("accept fiat *", &["signed"])]]
    );
}

#[test]
fn nothing_is_listed_without_filters_or_without_a_policy() {
    // Arrange
    let with_rules = accepted("accept * {\n    require: any(1)\n}\n");
    let mut without_policy = Project::new(&[ARGUMENT.to_owned()]);
    without_policy.accept_all("bob");

    // Act
    let under_rules = with_rules.evaluate();
    let under_none = without_policy.evaluate();

    // Assert
    assert_eq!(under_rules.left_out, []);
    assert_eq!(under_none.left_out, []);
}

#[test]
fn an_acceptance_left_out_is_listed_while_a_hold_stops_its_node() {
    // Arrange
    let mut project = accepted("accept fiat * {\n    require: any(1)\n    only: signed\n}\n");

    // Act
    project.hold("sato", "cell", "not shown");
    let evaluation = project.evaluate();

    // Assert: what the filters do to the acceptance does not hang on the
    // hold.
    assert_eq!(
        listed(&evaluation),
        [(Label::Accept, "bob", Some("cell"), None)]
    );
}

#[test]
fn a_release_a_release_rule_leaves_out_is_listed_with_its_hold() {
    // Arrange
    let mut project = accepted("release * {\n    require: any(1)\n    only: signed\n}\n");
    let hold = project.hold("sato", "cell", "not shown");

    // Act
    project.release("dave", &hold);
    let evaluation = project.evaluate();

    // Assert
    let id = hold.id().to_string();
    assert_eq!(
        listed(&evaluation),
        [(Label::Release, "dave", None, Some(id.as_str()))]
    );
    assert_eq!(
        evaluation.left_out[0].rules,
        [rule("release *", &["signed"])]
    );
}

#[test]
fn a_hold_a_hold_rule_leaves_out_is_listed_on_each_node_it_is_left_out_on() {
    // Arrange
    let mut project = accepted("hold * #power {\n    only: signed\n}\n");

    // Act
    let hold = project.hold("sato", "cell", "not shown");
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(
        evaluation.left_out,
        [LeftOutRecord {
            id: hold.id().to_string(),
            label: Label::Hold,
            by: inka_core::judge::Judge::of(&hold),
            target: "fiat:cell".to_owned(),
            node: Some("cell".to_owned()),
            hold: None,
            rules: vec![rule("hold * #power", &["signed"])],
            until: None,
        }]
    );
}

#[test]
fn a_hold_two_rules_leave_out_on_two_nodes_is_listed_once_a_node_with_both_rules() {
    // Arrange: `cell` and `twin` say the same thing, and two `hold` rules
    // select each of them.
    let mut project = under(
        TWINS,
        "hold * #power {\n    only: signed\n}\n\n\
         hold fiat * {\n    only: frontend(browser)\n}\n",
    );

    // Act: one hold, which reaches both nodes.
    let hold = project.hold("sato", "cell", "not shown");
    let evaluation = project.evaluate();

    // Assert: one entry a node, neither one a record nor one a rule, each
    // with both rules in the order of the file.
    let id = hold.id().to_string();
    let rules = vec![
        rule("hold * #power", &["signed"]),
        rule("hold fiat *", &["frontend(browser)"]),
    ];
    let entry = |node: &str| LeftOutRecord {
        id: id.clone(),
        label: Label::Hold,
        by: inka_core::judge::Judge::of(&hold),
        target: "fiat:cell".to_owned(),
        node: Some(node.to_owned()),
        hold: None,
        rules: rules.clone(),
        until: None,
    };
    assert_eq!(evaluation.left_out, [entry("cell"), entry("twin")]);
}

#[test]
fn a_record_left_out_reaches_the_page_as_the_evaluation_lists_it() {
    // Arrange: `bob` accepted in `inka review`, which the rule on fiats
    // leaves out.
    let project =
        accepted("accept fiat * {\n    require: any(1)\n    only: frontend(browser), signed\n}\n");
    let evaluation = project.evaluate();

    // Act
    let page = inka_core::wire::page(
        project.dir.path(),
        None,
        inka_core::identity::Issuers::shipped(),
    );

    // Assert: the page of the Web UI carries the record, serialized as a
    // front end reads it.
    let inka_core::wire::Page::Argument(snapshot) = page else {
        panic!("the project presents: {page:?}");
    };
    assert_eq!(snapshot.left_out, evaluation.left_out);
    let id = evaluation.left_out[0].id.clone();
    assert_eq!(
        serde_json::to_value(&snapshot).expect("the page serializes")["left_out"],
        serde_json::json!([{
            "id": id,
            "label": "accept",
            "by": { "reviewer": "bob", "display_name": null, "frontend": "review" },
            "target": "fiat:cell",
            "node": "cell",
            "rules": [{
                "rule": "accept fiat *",
                "filters": ["frontend(browser)", "signed"],
            }],
        }])
    );
}

#[test]
fn acceptances_and_holds_come_by_node_and_releases_after_them() {
    // Arrange: every kind of record left out at once.
    let mut project = accepted(
        "accept * {\n    require: any(1)\n    only: signed\n}\n\n\
         release * {\n    require: any(1)\n    only: signed\n}\n\n\
         hold fiat * {\n    only: signed\n}\n",
    );
    let on_root = project.hold("sato", "root", "not argued");
    project.hold("sato", "cell", "not shown");
    project.release("dave", &on_root);

    // Act
    let evaluation = project.evaluate();

    // Assert: in the view's order, `cell` before `root`.
    let id = on_root.id().to_string();
    assert_eq!(
        listed(&evaluation),
        [
            (Label::Accept, "bob", Some("cell"), None),
            (Label::Hold, "sato", Some("cell"), None),
            (Label::Accept, "bob", Some("root"), None),
            (Label::Release, "dave", None, Some(id.as_str())),
        ]
    );
}

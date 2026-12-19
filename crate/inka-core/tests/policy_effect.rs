//! What a rule changes (`docs/en/design/policy-language.md` → Reviewing the
//! policy, Where): for a rule added, changed and removed, the nodes it
//! selects, the nodes whose requirement differs between the version replaced
//! and the one in the file, and both requirements.

use std::fs;

use inka_core::policy::effect::{Asked, EffectError, NodeEffect, RuleChange, RuleEffect};
use inka_core::policy::{self, effect};
use inka_core::source::SourceMap;

mod common;
use common::format2::Project;

/// `root` rests on `bus`, which rests on `cell`; `doubt` argues against
/// `root`. `bus` and `cell` carry `#power`.
const ARGUMENT: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: bus
    defeaters: doubt
}

structure bus #power {
    ```

    the bus holds its voltage through every eclipse of the orbit, with the margin the analysis of the cells gives it

    and more
    ```
    supporters: cell
}

fiat cell #power {
    ```
    the cell
    ```
}

fiat doubt {
    ```
    the claim is too strong
    ```
}
";

const DECLARATIONS: &str = "\
role lead for #power { alice }
role chief { carol }
phases { draft, pdr, cdr }
";

/// A project of format 3 with `ARGUMENT` under the policy of `DECLARATIONS`,
/// `current` and `rules`, not accepted yet.
fn project(current: &str, rules: &str) -> Project {
    let project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write(&project, current, rules);
    project
}

/// Writes the policy of `project`: `DECLARATIONS`, `current`, and `rules`.
fn write(project: &Project, current: &str, rules: &str) {
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        text(current, rules),
    )
    .expect("the policy writes");
}

fn text(current: &str, rules: &str) -> String {
    format!("{DECLARATIONS}current {current}\n\n{rules}")
}

/// The policy `text` reads as.
fn parsed(text: &str) -> policy::ast::Policy {
    let mut map = SourceMap::new();
    let file = map.add_file("replaced.inkapolicy".into(), text.to_owned());
    let parse = policy::parse(file, text);
    assert!(parse.errors.is_empty(), "{:?}", parse.errors);
    parse.policy
}

/// What each rule changes in `project` when its policy replaces the one of
/// `current` and `rules`.
fn replacing(project: &Project, current: &str, rules: &str) -> Vec<RuleEffect> {
    let argument = project.argument();
    let now = argument.policy.as_ref().expect("the project has a policy");
    effect::effects(&argument.view, now, Some(&parsed(&text(current, rules))))
        .expect("the phases of both versions read")
}

/// The effect of the rule headed `heading` among `effects`.
fn of<'e>(effects: &'e [RuleEffect], heading: &str) -> &'e RuleEffect {
    effects
        .iter()
        .find(|effect| effect.heading == heading)
        .unwrap_or_else(|| panic!("no rule `{heading}` among {effects:?}"))
}

fn asked(rule: &str, require: &str, only: &[&str]) -> Asked {
    Asked {
        rule: rule.to_owned(),
        require: Some(require.to_owned()),
        only: only.iter().map(|&filter| filter.to_owned()).collect(),
        fresh_in: None,
    }
}

fn ids(changed: &[NodeEffect]) -> Vec<&str> {
    changed.iter().map(|node| node.id.as_str()).collect()
}

const ANYONE: &str = "accept * {\n    require: any(1)\n}\n";

#[test]
fn a_rule_added_changes_the_nodes_it_selects_from_what_was_asked_before() {
    // Arrange: the version replaced asks one acceptance of every node; the
    // one in the file also asks the lead of the `#power` nodes.
    let lead = "accept * #power {\n    require: role(lead)\n    only: signed\n}\n";
    let project = project("pdr", &format!("{ANYONE}{lead}"));

    // Act
    let effects = replacing(&project, "pdr", ANYONE);

    // Assert: the new rule selects the two `#power` nodes, and of each it
    // asks what it did not: before, the rule on every node alone; after,
    // both, in canonical order and in canonical form, which writes the
    // count of a role out.
    let added = of(&effects, "accept * #power");
    assert_eq!(added.part, "rule:accept * #power");
    assert_eq!(added.change, RuleChange::Added);
    assert_eq!(added.selects, ["bus", "cell"]);
    assert_eq!(ids(&added.changed), ["bus", "cell"]);
    let everyone = asked("accept *", "any(1)", &[]);
    for node in &added.changed {
        assert_eq!(node.before, std::slice::from_ref(&everyone));
        assert_eq!(
            node.after,
            [
                asked("accept * #power", "role(lead, 1)", &["signed"]),
                everyone.clone()
            ]
        );
    }
    // The rule both versions have changes nothing, and selects the nodes of
    // the pro side: `doubt` is on the con side, which `accept` is not about.
    let kept = of(&effects, "accept *");
    assert_eq!(kept.change, RuleChange::Same);
    assert_eq!(kept.selects, ["bus", "cell", "root"]);
    assert!(kept.changed.is_empty(), "{kept:?}");
}

#[test]
fn the_opening_of_a_description_is_its_first_line_cut_short() {
    // Arrange
    let rule = "accept bus {\n    require: role(lead)\n}\n";
    let project = project("pdr", rule);

    // Act
    let effects = replacing(&project, "pdr", "");

    // Assert: the first line that says something, cut to eighty characters
    // with an ellipsis; the node is told by its id and its kind.
    let [node] = of(&effects, "accept bus").changed.as_slice() else {
        panic!("one node changes: {effects:?}");
    };
    assert_eq!(node.id, "bus");
    assert_eq!(node.mode, inka_core::view::Mode::Structure);
    assert_eq!(
        node.opening,
        "the bus holds its voltage through every eclipse of the orbit, with the margin t…"
    );
    assert_eq!(node.opening.chars().count(), 80);
    // Nothing applied before: the built-in requirement was asked.
    assert!(node.before.is_empty(), "{node:?}");
}

#[test]
fn a_rule_whose_body_changed_changes_every_node_it_applies_to() {
    // Arrange: the rule on the `#power` nodes asked the lead, and asks the
    // lead and the chief.
    let before = "accept * #power {\n    require: role(lead)\n}\n";
    let after = "accept * #power {\n    require: role(chief) and role(lead)\n}\n";
    let project = project("pdr", after);

    // Act
    let effects = replacing(&project, "pdr", before);

    // Assert
    let [changed] = effects.as_slice() else {
        panic!("one rule: {effects:?}");
    };
    assert_eq!(changed.change, RuleChange::Changed);
    assert_eq!(changed.selects, ["bus", "cell"]);
    assert_eq!(ids(&changed.changed), ["bus", "cell"]);
    for node in &changed.changed {
        assert_eq!(
            node.before,
            [asked("accept * #power", "role(lead, 1)", &[])]
        );
        assert_eq!(
            node.after,
            [asked(
                "accept * #power",
                "role(chief, 1) and role(lead, 1)",
                &[]
            )]
        );
    }
}

#[test]
fn a_rule_whose_comment_alone_changed_is_changed_and_changes_no_requirement() {
    // Arrange
    let before = "accept cell {\n    require: role(lead)\n}\n";
    let after = "// The lead knows the cells.\naccept cell {\n    require: role(lead)\n}\n";
    let project = project("pdr", after);

    // Act
    let effects = replacing(&project, "pdr", before);

    // Assert: the part differs, since a comment is contract content; what
    // is asked of the node does not.
    let rule = of(&effects, "accept cell");
    assert_eq!(rule.change, RuleChange::Changed);
    assert_eq!(rule.selects, ["cell"]);
    assert!(rule.changed.is_empty(), "{rule:?}");
}

#[test]
fn a_rule_removed_changes_the_nodes_it_selected_back_to_what_the_rest_asks() {
    // Arrange: the version replaced had a rule on `cell` that the one in
    // the file has not.
    let on_cell = "accept cell {\n    require: role(chief)\n    only: fresh, signed\n}\n";
    let project = project("pdr", "");

    // Act
    let effects = replacing(&project, "pdr", on_cell);

    // Assert: the rule is listed though the file has it no more, with the
    // node it selected; after it, nothing applies to the node.
    let [removed] = effects.as_slice() else {
        panic!("one rule: {effects:?}");
    };
    assert_eq!(removed.change, RuleChange::Removed);
    assert_eq!(removed.heading, "accept cell");
    assert_eq!(removed.selects, ["cell"]);
    let [node] = removed.changed.as_slice() else {
        panic!("one node changes: {removed:?}");
    };
    assert_eq!(node.id, "cell");
    assert_eq!(node.opening, "the cell");
    assert_eq!(
        node.before,
        [Asked {
            fresh_in: Some("pdr".to_owned()),
            ..asked("accept cell", "role(chief, 1)", &["fresh", "signed"])
        }]
    );
    assert!(node.after.is_empty(), "{node:?}");
}

#[test]
fn a_rule_with_another_selector_is_one_removed_and_one_added() {
    // Arrange: the selector of a rule was edited from `cell` to `bus`.
    let before = "accept cell {\n    require: role(lead)\n}\n";
    let after = "accept bus {\n    require: role(lead)\n}\n";
    let project = project("pdr", after);

    // Act
    let effects = replacing(&project, "pdr", before);

    // Assert: the rules of the file first, then those it has no more.
    let changes: Vec<(&str, RuleChange, Vec<&str>)> = effects
        .iter()
        .map(|effect| (effect.heading.as_str(), effect.change, ids(&effect.changed)))
        .collect();
    assert_eq!(
        changes,
        [
            ("accept bus", RuleChange::Added, vec!["bus"]),
            ("accept cell", RuleChange::Removed, vec!["cell"]),
        ]
    );
}

#[test]
fn a_rule_that_starts_to_apply_with_the_phase_changes_its_nodes_though_its_text_is_the_same() {
    // Arrange: a rule that applies from `cdr` on, in a policy whose
    // `current` moves from `pdr` to `cdr`.
    let rule = "accept cell when phase >= cdr {\n    require: role(chief)\n}\n";
    let project = project("cdr", rule);

    // Act
    let effects = replacing(&project, "pdr", rule);

    // Assert: the rule is the same part, and asks of `cell` what it did
    // not ask before.
    let [same] = effects.as_slice() else {
        panic!("one rule: {effects:?}");
    };
    assert_eq!(same.change, RuleChange::Same);
    assert_eq!(same.selects, ["cell"]);
    let [node] = same.changed.as_slice() else {
        panic!("one node changes: {same:?}");
    };
    assert!(node.before.is_empty(), "{node:?}");
    assert_eq!(
        node.after,
        [asked(
            "accept cell when phase >= cdr",
            "role(chief, 1)",
            &[]
        )]
    );
}

#[test]
fn rules_of_each_label_are_asked_of_the_side_they_are_about() {
    // Arrange: one rule of each label on every node.
    let rules = "resolved * {\n    require: role(chief)\n}\n\
                 release * {\n    require: holder\n}\n\
                 hold * {\n    only: signed\n}\n";
    let project = project("pdr", rules);

    // Act: against a version with none of them.
    let effects = replacing(&project, "pdr", "");

    // Assert: `resolved` is about the con side; `release` and `hold` are
    // about the holds on a node of either side. A `hold` rule has no
    // requirement, only filters.
    assert_eq!(of(&effects, "resolved *").selects, ["doubt"]);
    assert_eq!(
        of(&effects, "release *").selects,
        ["bus", "cell", "doubt", "root"]
    );
    let hold = of(&effects, "hold *");
    assert_eq!(ids(&hold.changed), ["bus", "cell", "doubt", "root"]);
    assert_eq!(
        hold.changed[0].after,
        [Asked {
            rule: "hold *".to_owned(),
            require: None,
            only: vec!["signed".to_owned()],
            fresh_in: None,
        }]
    );
    // What is asked of a node is that of the rules of the same label only.
    assert_eq!(
        of(&effects, "release *").changed[0].after,
        [asked("release *", "holder", &[])]
    );
}

#[test]
fn a_rule_on_the_policy_selects_parts_and_no_node() {
    // Arrange
    let rules = "accept policy role * {\n    require: role(chief)\n}\n";
    let project = project("pdr", rules);

    // Act
    let effects = replacing(&project, "pdr", "");

    // Assert
    let [rule] = effects.as_slice() else {
        panic!("one rule: {effects:?}");
    };
    assert_eq!(rule.part, "rule:accept policy role *");
    assert!(
        rule.selects.is_empty() && rule.changed.is_empty(),
        "{rule:?}"
    );
    assert_eq!(rule.selects_parts, ["role:chief", "role:lead"]);
}

#[test]
fn a_first_version_adds_every_rule_and_the_version_replaced_is_read_from_the_store() {
    // Arrange: a first version, made formal, and then a change of it.
    let first = "accept cell {\n    require: role(lead)\n}\n";
    let mut project = project("pdr", first);
    let argument = project.argument();
    let policy = argument.policy.as_ref().expect("a policy");

    // Act: under no policy.
    let effects = effect::of_change(&argument.view, policy, &project.all_records(), None)
        .expect("nothing is replaced");

    // Assert
    let [added] = effects.as_slice() else {
        panic!("one rule: {effects:?}");
    };
    assert_eq!(added.change, RuleChange::Added);
    assert_eq!(ids(&added.changed), ["cell"]);

    // Arrange: the first version is formal and stored; the file changes.
    project.found_policy("founder");
    let replaced = project.policy_version();
    write(
        &project,
        "pdr",
        "accept cell {\n    require: role(chief)\n}\n",
    );
    let argument = project.argument();
    let policy = argument.policy.as_ref().expect("a policy");

    // Act: against the stored version, by its hash.
    let effects = effect::of_change(
        &argument.view,
        policy,
        &project.all_records(),
        Some(replaced),
    )
    .expect("the version replaced is stored");

    // Assert
    let [changed] = effects.as_slice() else {
        panic!("one rule: {effects:?}");
    };
    assert_eq!(changed.change, RuleChange::Changed);
    assert_eq!(
        changed.changed[0].before,
        [asked("accept cell", "role(lead, 1)", &[])]
    );
    assert_eq!(
        changed.changed[0].after,
        [asked("accept cell", "role(chief, 1)", &[])]
    );

    // A version that is not stored is said so, and nothing is computed
    // against another.
    let unknown = argument
        .policy_canonical
        .as_ref()
        .expect("a canonical form")
        .version;
    assert_eq!(
        effect::of_change(
            &argument.view,
            policy,
            &project.all_records(),
            Some(unknown)
        ),
        Err(EffectError::NotStored(unknown))
    );
}

#[test]
fn a_rule_that_keeps_fresh_records_changes_its_nodes_when_the_phase_moves() {
    // Arrange: `fresh` keeps the records of the current phase, and
    // `current` moves from `pdr` to `cdr`; `fresh(pdr)` names its phase.
    let rules = "accept bus {\n    require: any(1)\n    only: fresh(pdr)\n}\n\
                 accept cell {\n    require: any(1)\n    only: fresh\n}\n";
    let project = project("cdr", rules);

    // Act
    let effects = replacing(&project, "pdr", rules);

    // Assert: the text of both rules is the same. The one with `fresh` asks
    // for records of another phase, which is said with the phase of each
    // version; the one that names its phase asks what it asked.
    let fresh = of(&effects, "accept cell");
    assert_eq!(fresh.change, RuleChange::Same);
    let [node] = fresh.changed.as_slice() else {
        panic!("one node changes: {fresh:?}");
    };
    let in_phase = |phase: &str| Asked {
        fresh_in: Some(phase.to_owned()),
        ..asked("accept cell", "any(1)", &["fresh"])
    };
    assert_eq!(node.before, [in_phase("pdr")]);
    assert_eq!(node.after, [in_phase("cdr")]);
    assert!(of(&effects, "accept bus").changed.is_empty(), "{effects:?}");
}

#[test]
fn a_phase_a_version_does_not_declare_and_a_stored_version_that_does_not_read_are_errors() {
    use inka_core::eval::EvalError;

    // Arrange: a rule of the version replaced names a phase its `phases`
    // does not list.
    let project = project("pdr", "");
    let argument = project.argument();
    let now = argument.policy.as_ref().expect("a policy");
    let unknown = parsed(&text(
        "pdr",
        "accept cell when phase >= frr {\n    require: any(1)\n}\n",
    ));

    // Act and assert: it cannot be compared, in either version.
    let named = |error: Result<Vec<RuleEffect>, EvalError>| match error {
        Err(EvalError::UnknownPolicyPhase { phase }) => phase,
        other => panic!("an unknown phase: {other:?}"),
    };
    assert_eq!(
        named(effect::effects(&argument.view, now, Some(&unknown))),
        "frr"
    );
    assert_eq!(
        named(effect::effects(&argument.view, &unknown, Some(now))),
        "frr"
    );

    // Arrange: a file under the name of a version, in the store, whose
    // text is not a policy.
    let hash = argument
        .policy_canonical
        .as_ref()
        .expect("a canonical form")
        .version;
    let records = inka_core::records::Records::V3 {
        nodes: Vec::new(),
        parts: Vec::new(),
        versions: vec![(hash, "accept {".to_owned())],
    };

    // Act and assert: it is not a version anything can be compared with.
    assert_eq!(
        effect::of_change(&argument.view, now, &records, Some(hash)),
        Err(EffectError::NotStored(hash))
    );
}

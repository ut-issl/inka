//! The page the Web UI receives, held against the commands it must agree
//! with and against the fixtures the front end is tested on.

use std::fs;
use std::path::{Path, PathBuf};

use inka_core::argument::load_argument;
use inka_core::eval::evaluate;
use inka_core::identity::Issuers;
use inka_core::queue::{QueueChoice, QueueOrder, StateFilter};
use inka_core::records;
use inka_core::review::{QueueState, derive_queue};
use inka_core::wire::{Page, ReviewGroup, Snapshot, Status, page, page_chosen};

mod common;
use common::fixture_dir;

const FIXTURES: [&str; 2] = ["aocs", "dogfood"];

/// The words for who made a judgement and where, as the front ends are tested
/// on them: the Web UI builds the same words in TypeScript
/// (`web/src/model/wording.test.ts`), and `inka review` lists them
/// (`crate/inka-cli/src/review.rs`), from this one file.
fn wording() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/fixtures/wording.json");
    serde_json::from_str(&fs::read_to_string(&path).expect("the wording fixture reads"))
        .expect("the wording fixture is JSON")
}

#[test]
fn who_and_where_are_worded_as_the_front_ends_are_tested_on() {
    use inka_core::eval::BlameReason;
    use inka_core::judge::{self, Judge};

    // Arrange
    let wording = wording();
    let cases = wording["judges"].as_array().expect("judges");
    let judges: Vec<Judge> = cases
        .iter()
        .map(|case| serde_json::from_value(case["judge"].clone()).expect("a judge"))
        .collect();

    // Act & Assert: each judge, and all of them in one line. The two that
    // share a display name are told apart by the reviewer name beside it.
    for (case, judge) in cases.iter().zip(&judges) {
        assert_eq!(judge.to_string(), case["text"], "{case}");
    }
    assert_eq!(judges[0].display_name, judges[1].display_name);
    assert_ne!(judges[0].to_string(), judges[1].to_string());
    assert_eq!(judge::list(&judges), wording["list"]);
    // In the reasons `inka eval` gives, and the code lens repeats.
    assert_eq!(
        BlameReason::ChangedSinceAccepted { by: judges.clone() }.to_string(),
        wording["blame"]["changed_since_accepted"]
    );
    assert_eq!(
        BlameReason::OnHold {
            by: judges[2].clone(),
            comment: "not given".to_owned(),
            target: "fiat:leaf".to_owned(),
            unmet: Vec::new(),
        }
        .to_string(),
        wording["blame"]["on_hold"]
    );
    assert_eq!(
        BlameReason::OnHold {
            by: judges[2].clone(),
            comment: "not given".to_owned(),
            target: "fiat:leaf".to_owned(),
            unmet: vec!["release * held #power".to_owned()],
        }
        .to_string(),
        wording["blame"]["on_hold_unmet"]
    );
    // What a hold a `hold` rule leaves out on a node is marked with.
    assert_eq!(
        inka_core::eval::left_out_by("hold * #power"),
        wording["hold"]["left_out"]
    );
    assert_eq!(
        BlameReason::RuleNotMet {
            rule: "accept structure * #power except heritage_bus".to_owned(),
        }
        .to_string(),
        wording["blame"]["rule_not_met"]
    );
    // And a person alone, as a session that records is named.
    assert_eq!(judges[0].person(), wording["recording_as"]["signed"]);
    assert_eq!(judges[2].person(), wording["recording_as"]["unsigned"]);
}

#[test]
fn records_left_out_are_worded_as_the_front_ends_are_tested_on() {
    use inka_core::eval::{LeftOutRecord, left_out_count, left_out_entry};

    // Arrange
    let wording = wording();
    let cases = wording["left_out"]["entries"]
        .as_array()
        .expect("left-out entries");

    // Act & Assert: the count; an acceptance, a release and a hold left
    // out by rules, the last by two; and an accept, a resolved and a
    // dismissal left out by their own `until`: past it, naming a phase
    // that is not listed, and in a project without phases.
    assert_eq!(left_out_count(cases.len()), wording["left_out"]["count"]);
    for case in cases {
        let record: LeftOutRecord =
            serde_json::from_value(case["record"].clone()).expect("a record left out");
        assert_eq!(left_out_entry(&record), case["text"], "{case}");
    }
}

#[test]
fn a_policy_that_is_not_formal_is_worded_as_the_front_ends_are_tested_on() {
    use inka_core::policy::formal::{NotFormal, not_formal_lines};

    // Arrange: parts that lack acceptances to replace a version, none
    // missing under no policy, two versions named that are not formal, one
    // of them kept out by a hold on a part of its own and by one on a part
    // of a version it rests on, and a hold on a part; a policy no
    // acceptance of which names a version; and one whose `current` lacks
    // an acceptance under a rule that asks `eval-clean`.
    let wording = wording();
    for case in [
        "policy_not_formal",
        "policy_not_formal_unnamed",
        "policy_not_formal_eval_clean",
    ] {
        let case = &wording[case];
        let not_formal: NotFormal = serde_json::from_value(case["not_formal"].clone())
            .expect("a policy that is not formal");

        // Act
        let lines = not_formal_lines(&not_formal);

        // Assert
        assert_eq!(serde_json::json!(lines), case["lines"]);
    }
}

fn snapshot(name: &str) -> Snapshot {
    match page(&fixture_dir(name), None, Issuers::shipped()) {
        Page::Argument(snapshot) => snapshot,
        Page::Rejected(rejection) => panic!("fixture `{name}` should present: {rejection:?}"),
    }
}

/// The page of a fixture project as the front end's tests read it.
fn fixture_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../web/fixtures")
        .join(format!("{name}.page.json"))
}

/// The front end is developed and tested against these files, so they are
/// what the server would send for the fixture projects, byte for byte.
/// Regenerate with `INKA_UPDATE_GENERATED=1 cargo test -p inka-core`.
#[test]
fn the_front_end_fixtures_are_the_pages_of_the_fixture_projects() {
    for name in FIXTURES {
        // Arrange
        let path = fixture_file(name);

        // Act
        let mut fresh =
            serde_json::to_string_pretty(&page(&fixture_dir(name), None, Issuers::shipped()))
                .expect("a page serializes");
        fresh.push('\n');

        // Assert
        if std::env::var_os("INKA_UPDATE_GENERATED").is_some() {
            fs::write(&path, &fresh).expect("the fixture is written");
        }
        let stored = fs::read_to_string(&path).unwrap_or_default();
        assert!(
            stored == fresh,
            "{} is out of date; run `INKA_UPDATE_GENERATED=1 cargo test -p inka-core`",
            path.display()
        );
    }
}

#[test]
fn a_page_names_no_path_outside_the_project() {
    for name in FIXTURES {
        // Arrange & Act
        let snapshot = snapshot(name);

        // Assert: nothing machine-specific can reach a checked-in fixture.
        assert_eq!(snapshot.warnings, []);
    }
}

#[test]
fn statuses_agree_with_eval() {
    for name in FIXTURES {
        // Arrange
        let dir = fixture_dir(name);
        let argument = load_argument(&dir).expect("the fixture loads");
        let records = records::load(
            &records::store_dir(&dir),
            inka_core::identity::Issuers::shipped(),
        )
        .expect("the records load");
        let evaluation = evaluate(
            &argument.view,
            &argument.manifest.phases,
            argument.policy.as_ref(),
            &records,
            &argument.evidence,
        )
        .expect("the fixture evaluates");

        // Act
        let snapshot = snapshot(name);

        // Assert
        assert_eq!(
            snapshot.established as usize,
            evaluation.established_count()
        );
        assert_eq!(snapshot.total as usize, evaluation.total());
        for (node, verdict) in snapshot.nodes.iter().zip(&evaluation.nodes) {
            assert_eq!(node.id, verdict.id);
            assert_eq!(
                matches!(node.status, Status::Established),
                verdict.established
            );
        }
        let blamed: Vec<&str> = snapshot
            .nodes
            .iter()
            .filter(|node| matches!(node.status, Status::Blamed { .. }))
            .map(|node| node.id.as_str())
            .collect();
        let expected: Vec<&str> = evaluation
            .blame
            .iter()
            .map(|blame| blame.node.as_str())
            .collect();
        assert_eq!(blamed, expected);
    }
}

#[test]
fn the_queue_agrees_with_review() {
    // Without a reviewer, and for one who has recorded nothing and so is
    // offered every target the others accepted.
    let cases = FIXTURES
        .into_iter()
        .flat_map(|name| [(name, None), (name, Some("a newcomer"))]);
    for (name, reviewer) in cases {
        // Arrange
        let dir = fixture_dir(name);
        let argument = load_argument(&dir).expect("the fixture loads");
        let records = records::load(
            &records::store_dir(&dir),
            inka_core::identity::Issuers::shipped(),
        )
        .expect("the records load");
        let queue = derive_queue(
            &argument.view,
            &argument.manifest.phases,
            argument.policy.as_ref(),
            &records,
            &argument.evidence,
            reviewer,
        )
        .expect("the fixture's queue derives");
        let of = |wanted: fn(&QueueState) -> bool| -> Vec<&str> {
            queue
                .items
                .iter()
                .filter(|item| wanted(&item.state))
                .map(|item| item.id.as_str())
                .collect()
        };

        // Act
        let snapshot = match page(&dir, reviewer, Issuers::shipped()) {
            Page::Argument(snapshot) => snapshot,
            Page::Rejected(rejection) => panic!("fixture `{name}` should present: {rejection:?}"),
        };

        // Assert: the walk is the interactive session's, the groups are
        // `--list`'s sections.
        assert_eq!(snapshot.queue.walk, of(QueueState::takes_decision));
        for group in &snapshot.queue.groups {
            let expected: Vec<&str> = match group.state {
                ReviewGroup::NotAccepted => of(|state| matches!(state, QueueState::NotAccepted)),
                ReviewGroup::ChangedSinceAccepted => {
                    of(|state| matches!(state, QueueState::ChangedSinceAccepted { .. }))
                }
                ReviewGroup::AcceptedByOthers => {
                    of(|state| matches!(state, QueueState::AcceptedByOthers { .. }))
                }
                ReviewGroup::OnHold => of(|state| matches!(state, QueueState::OnHold { .. })),
                ReviewGroup::Blocked => queue.blocked.iter().map(|item| item.id.as_str()).collect(),
            };
            assert_eq!(group.targets, expected);
            assert_ne!(group.targets.len(), 0);
        }
        let listed: usize = snapshot
            .queue
            .groups
            .iter()
            .map(|group| group.targets.len())
            .sum();
        assert_eq!(listed, queue.items.len() + queue.blocked.len());
    }
}

/// The choices a reviewer can make that the comparison below runs through:
/// each order, and each kind of filter.
fn choices() -> Vec<QueueChoice> {
    let mut choices: Vec<QueueChoice> = QueueOrder::ALL
        .into_iter()
        .map(|order| QueueChoice::new(Vec::new(), &[], &[], order))
        .collect();
    choices.push(QueueChoice::new(
        vec![StateFilter::NotAccepted, StateFilter::Blocked],
        &[],
        &[],
        QueueOrder::RootsDown,
    ));
    choices.push(QueueChoice::new(
        Vec::new(),
        &["safety".to_owned()],
        &[],
        QueueOrder::ById,
    ));
    choices.push(QueueChoice::new(
        Vec::new(),
        &[],
        &["::".to_owned()],
        QueueOrder::ByFile,
    ));
    choices
}

#[test]
fn a_chosen_queue_is_the_one_the_command_line_lists_for_the_same_choice() {
    for name in FIXTURES {
        for choice in choices() {
            // Arrange: what `inka review` lists and walks for the choice.
            let dir = fixture_dir(name);
            let argument = load_argument(&dir).expect("the fixture loads");
            let records = records::load(
                &records::store_dir(&dir),
                inka_core::identity::Issuers::shipped(),
            )
            .expect("the records load");
            let whole = derive_queue(
                &argument.view,
                &argument.manifest.phases,
                argument.policy.as_ref(),
                &records,
                &argument.evidence,
                None,
            )
            .expect("the fixture's queue derives");
            let listed = choice.arrange(&argument.view, &whole);

            // Act
            let snapshot = match page_chosen(&dir, None, Issuers::shipped(), &choice) {
                Page::Argument(snapshot) => snapshot,
                Page::Rejected(rejection) => {
                    panic!("fixture `{name}` should present: {rejection:?}")
                }
            };

            // Assert: the same targets in the same order, the walk and every
            // section; and the size of the whole queue.
            let walk: Vec<&str> = listed
                .items
                .iter()
                .filter(|item| item.state.takes_decision())
                .map(|item| item.id.as_str())
                .collect();
            assert_eq!(snapshot.queue.walk, walk, "{name} {choice:?}");
            let sections: Vec<String> = snapshot
                .queue
                .groups
                .iter()
                .flat_map(|group| group.targets.clone())
                .collect();
            let mut expected: Vec<String> = Vec::new();
            for state in StateFilter::ALL {
                if state == StateFilter::Blocked {
                    expected.extend(listed.blocked.iter().map(|item| item.id.clone()));
                } else {
                    expected.extend(
                        listed
                            .items
                            .iter()
                            .filter(|item| StateFilter::of(&item.state) == state)
                            .map(|item| item.id.clone()),
                    );
                }
            }
            assert_eq!(sections, expected, "{name} {choice:?}");
            if choice == QueueChoice::default() {
                assert_eq!(snapshot.listing, None, "{name}");
                continue;
            }
            let listing = snapshot
                .listing
                .expect("a chosen page says what was chosen");
            assert_eq!(listing.filters, choice.filters());
            assert_eq!(
                listing.whole_targets as usize,
                whole.items.len() + whole.blocked.len()
            );
        }
    }
}

#[test]
fn a_filter_by_tag_or_namespace_narrows_every_node_and_one_by_state_does_not() {
    for name in FIXTURES {
        let dir = fixture_dir(name);
        let argument = load_argument(&dir).expect("the fixture loads");
        let whole = match page(&dir, None, Issuers::shipped()) {
            Page::Argument(snapshot) => snapshot,
            Page::Rejected(rejection) => panic!("fixture `{name}` should present: {rejection:?}"),
        };
        let chosen =
            |choice: &QueueChoice| match page_chosen(&dir, None, Issuers::shipped(), choice) {
                Page::Argument(snapshot) => snapshot,
                Page::Rejected(rejection) => {
                    panic!("fixture `{name}` should present: {rejection:?}")
                }
            };

        // A tag: every node listed carries it, in the order of the whole list.
        let tag = argument
            .view
            .nodes
            .iter()
            .flat_map(|node| node.tags.clone())
            .next();
        if let Some(tag) = tag {
            let tagged = chosen(&QueueChoice::new(
                Vec::new(),
                std::slice::from_ref(&tag),
                &[],
                QueueOrder::default(),
            ));
            let expected: Vec<String> = whole
                .order
                .iter()
                .filter(|id| {
                    argument
                        .view
                        .node(id)
                        .is_some_and(|node| node.tags.contains(&tag))
                })
                .cloned()
                .collect();
            assert_eq!(tagged.order, expected, "{name} #{tag}");
            let listing = tagged.listing.expect("a chosen page says what was chosen");
            assert_eq!(listing.tags, std::slice::from_ref(&tag));
            assert!(listing.filters);
        }

        // The root namespace: the nodes at the root.
        let root = chosen(&QueueChoice::new(
            Vec::new(),
            &[],
            &["::".to_owned()],
            QueueOrder::default(),
        ));
        let at_root: Vec<String> = whole
            .order
            .iter()
            .filter(|id| {
                argument
                    .view
                    .node(id)
                    .is_some_and(|node| node.namespace.is_empty())
            })
            .cloned()
            .collect();
        assert_eq!(root.order, at_root, "{name}");
        assert_eq!(root.listing.expect("listed").namespaces, [String::new()]);

        // A state narrows the queue only: every node is still listed, and the
        // whole queue is counted as it is.
        let blocked = chosen(&QueueChoice::new(
            vec![StateFilter::Blocked],
            &[],
            &[],
            QueueOrder::default(),
        ));
        assert_eq!(blocked.order, whole.order, "{name}");
        let listing = blocked.listing.expect("listed");
        assert_eq!(listing.states, ["blocked"]);
        let groups: usize = whole
            .queue
            .groups
            .iter()
            .map(|group| group.targets.len())
            .sum();
        assert_eq!(listing.whole_targets as usize, groups, "{name}");
        assert_eq!(
            listing.whole_walk as usize,
            whole.queue.walk.len(),
            "{name}"
        );
    }
}

#[test]
fn the_default_choice_leaves_the_page_as_it_is() {
    for name in FIXTURES {
        let dir = fixture_dir(name);
        let plain = page(&dir, None, Issuers::shipped());
        let chosen = page_chosen(&dir, None, Issuers::shipped(), &QueueChoice::default());
        assert_eq!(plain, chosen, "{name}");
    }
}

#[test]
fn every_node_is_ordered_once_after_its_parents() {
    for name in FIXTURES {
        // Arrange & Act
        let snapshot = snapshot(name);

        // Assert
        assert_eq!(snapshot.order.len(), snapshot.nodes.len());
        let position = |id: &str| {
            snapshot
                .order
                .iter()
                .position(|ordered| ordered == id)
                .expect("every node is ordered")
        };
        for node in &snapshot.nodes {
            for parent in &node.parents {
                assert!(position(parent) < position(&node.id));
            }
        }
    }
}

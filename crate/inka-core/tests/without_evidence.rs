//! A bind whose evidence is not imported: hashed
//! with its reference, it takes a hold and an abstain, and, on the con side,
//! a dismissal; it takes no accept or resolved until its evidence is there
//! (`spec.md`, Sides, Hashing and Recording).
//!
//! The projects are held in memory.

use std::path::Path;

use inka_core::argument::{Argument, load_argument_with};
use inka_core::eval::{Evaluation, evaluate};
use inka_core::hash::LocalView;
use inka_core::record::Timestamp;
use inka_core::record::node::{Frontend, Label, Record};
use inka_core::records;
use inka_core::review::{self, DecideError, Expected, Operation, Refusal, Reviewer};
use inka_core::storage::{InMemory, ReadText};

const PROJECT: &str = "project";

/// `root` rests on `leaf` and is argued against by `contrary`, a bind on
/// the test `t::contrary`, and by `calc`, a bind on veriq evidence.
const ARGUMENT: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n    defeaters:\n        contrary,\n        calc\n}\n\n\
     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
     bind contrary {\n    ```\n    a test shows the contrary\n    ```\n    test: \"t::contrary\"\n}\n\n\
     bind calc {\n    ```\n    a calculation shows the contrary\n    ```\n    veriq: \"calc/contrary\"\n}\n";

/// The manifest of the project, with evidence files when `evidence`.
fn manifest(evidence: bool) -> String {
    let files = if evidence {
        "\n[evidence]\nfiles = [\"evidence.json\"]\n"
    } else {
        ""
    };
    format!("[project]\nname = \"t\"\n\n[values]\nfiles = []\n{files}")
}

/// Evidence for the test `t::contrary`, whose one execution has `outcome`.
fn evidence(outcome: &str) -> String {
    format!(
        r#"{{"v":1,"provenance":{{"capsula_run_id":"r","source_revision":"s"}},"tests":[{{"id":"t::contrary","body":"assert it","executions":[{{"case":"default","outcome":"{outcome}"}}]}}]}}"#
    )
}

/// The project, without the evidence of any bind.
fn project() -> InMemory {
    let storage = InMemory::new();
    storage.put(Path::new(PROJECT).join("inka.toml"), manifest(false));
    storage.put(Path::new(PROJECT).join("argument").join("a.inka"), ARGUMENT);
    storage
}

/// Imports evidence for `t::contrary`, with `outcome`.
fn import(storage: &InMemory, outcome: &str) {
    storage.put(Path::new(PROJECT).join("inka.toml"), manifest(true));
    storage.put(Path::new(PROJECT).join("evidence.json"), evidence(outcome));
}

/// A copy of what `storage` holds, read through a reader of its own.
fn reading_of(storage: &InMemory) -> InMemory {
    let copy = InMemory::new();
    for path in files(storage, Path::new(PROJECT)) {
        copy.put(&path, storage.get(&path).expect("held"));
    }
    copy
}

fn files(storage: &InMemory, dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = storage.list(dir) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .flat_map(|entry| match entry.kind {
            inka_core::storage::EntryKind::Directory => files(storage, &entry.path),
            _ => vec![entry.path],
        })
        .collect()
}

fn argument(storage: &InMemory) -> Argument {
    load_argument_with(Path::new(PROJECT), &reading_of(storage)).expect("the project loads")
}

fn instant(second: u32) -> Timestamp {
    format!("2026-12-11T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

/// Applies `operation` for `approver`, as `inka review` does with a
/// decision given as arguments: on a reading of the project as it is now,
/// whose writes are then the project's.
fn apply(
    project: &InMemory,
    approver: &str,
    operation: Operation,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    let storage = &reading_of(project);
    let applied = apply_on(storage, approver, operation, second);
    for path in files(storage, Path::new(PROJECT)) {
        project.put(&path, storage.get(&path).expect("held"));
    }
    applied
}

fn apply_on(
    storage: &InMemory,
    approver: &str,
    operation: Operation,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    let argument = load_argument_with(Path::new(PROJECT), storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT));
    review::check_store(&store, storage, inka_core::identity::Issuers::shipped())
        .expect("the store reads");
    let reviewer = Reviewer {
        storage,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::ReviewArgs,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        Expected::default(),
        operation,
        instant(second),
    )
    .map(inka_core::records::Records::into_nodes)
}

fn refusal(error: DecideError) -> Refusal {
    match error {
        DecideError::Refused(refusal) => refusal,
        other => panic!("refused by a rule, got {other}"),
    }
}

/// The page the reviewer `reviewer` is given, as JSON.
fn page(storage: &InMemory, reviewer: &str) -> serde_json::Value {
    let reading = reading_of(storage);
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT));
    let page = review::page(
        &argument,
        &store,
        &reading,
        Some(reviewer),
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page reads");
    serde_json::to_value(&page.snapshot).expect("a page serializes")
}

fn node<'p>(page: &'p serde_json::Value, id: &str) -> &'p serde_json::Value {
    page["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["id"] == id)
        .unwrap_or_else(|| panic!("`{id}` is on the page"))
}

/// The current view hash of the node `id`, as the page has it.
fn hash_of(storage: &InMemory, id: &str) -> String {
    node(&page(storage, "nobody"), id)["view_hash"]
        .as_str()
        .unwrap_or_else(|| panic!("`{id}` has a hash"))
        .to_owned()
}

fn hold(target: &str, comment: &str) -> Operation {
    Operation::Hold {
        target: target.to_owned(),
        comment: Some(comment.to_owned()),
    }
}

fn dismiss(target: &str, comment: Option<&str>) -> Operation {
    Operation::Dismiss {
        target: target.to_owned(),
        comment: comment.map(str::to_owned),
        until: None,
    }
}

/// Registers the defeaters of the source, as a session does when it
/// starts, and releases each registration hold again.
fn registered_and_released(storage: &InMemory) {
    let registered = apply(storage, "carol", Operation::Register, 1).expect("registered");
    for (second, hold) in (2..).zip(registered) {
        apply(
            storage,
            "carol",
            Operation::Release {
                hold: hold.id(),
                comment: Some("registered and read".to_owned()),
            },
            second,
        )
        .expect("released");
    }
}

#[test]
fn a_bind_without_its_evidence_has_a_hash_and_another_once_the_evidence_is_imported() {
    // Arrange
    let storage = project();
    let without = argument(&storage);
    let node = without.view.node("contrary").expect("the bind");

    // Act: the hash without the evidence, and with it.
    let absent = LocalView::of_node(&without.view, node, None)
        .expect("a bind is hashed without its evidence")
        .view_hash();
    import(&storage, "pass");
    let with = hash_of(&storage, "contrary");

    // Assert
    assert_eq!(hash_of(&project(), "contrary"), absent.to_string());
    assert_ne!(with, absent.to_string());
    // A bind on veriq evidence has a hash too.
    assert!(node_has_hash(&page(&storage, "carol"), "calc"));
}

fn node_has_hash(page: &serde_json::Value, id: &str) -> bool {
    node(page, id)["view_hash"].is_string()
}

#[test]
fn a_bind_without_its_evidence_takes_a_hold_and_an_abstain_and_no_acceptance() {
    // Arrange: `leaf` is given a pro-side bind of its own, without
    // evidence.
    let storage = project();
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT.replace("supporters: leaf", "supporters: leaf, shown")
            + "\nbind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::shown\"\n}\n",
    );

    // Act / Assert: a hold and an abstain are recorded, on either side.
    let held = apply(&storage, "alice", hold("shown", "not shown yet"), 1).expect("a hold");
    assert_eq!(held[0].label(), Label::Hold);
    let abstained = apply(
        &storage,
        "bob",
        Operation::Abstain {
            target: "contrary".to_owned(),
            comment: None,
        },
        2,
    )
    .expect("an abstain");
    assert_eq!(abstained[0].label(), Label::Abstain);

    // A bind on veriq evidence, which is not evaluated, takes a hold too.
    let on_veriq = apply(&storage, "carol", hold("calc", "not evaluated yet"), 5).expect("a hold");
    assert_eq!(on_veriq[0].label(), Label::Hold);

    // An accept and a resolved are refused, with the words of the reason.
    let acceptance = |target: &str| Operation::Accept {
        target: target.to_owned(),
        comment: Some("fine".to_owned()),
        until: None,
    };
    // The project imports no test evidence yet, which is said.
    let accept = refusal(apply(&storage, "carol", acceptance("shown"), 3).expect_err("refused"));
    assert_eq!(
        accept.to_string(),
        "`shown` takes no accept now: the project imports no test evidence: nothing provides \
         `t::shown`"
    );
    let resolved = refusal(apply(&storage, "carol", acceptance("calc"), 4).expect_err("refused"));
    assert_eq!(
        resolved.to_string(),
        "`calc` takes no resolved now: veriq evidence is not evaluated yet"
    );

    // The page offers each what it takes, and says why its evidence is not
    // there.
    let sent = page(&storage, "carol");
    assert_eq!(node(&sent, "shown")["situation"], "pro_without_evidence");
    assert_eq!(node(&sent, "contrary")["situation"], "con_without_evidence");
    assert_eq!(
        node(&sent, "contrary")["without_evidence"],
        serde_json::json!({"cause": "no_evidence_configured", "target": "t::contrary"})
    );
    assert_eq!(
        node(&sent, "calc")["without_evidence"],
        serde_json::json!({"cause": "veriq_not_evaluated"})
    );
    assert_eq!(node(&sent, "leaf").get("without_evidence"), None);

    // Evidence is imported that lacks the test of `shown`: the words and
    // the data say the evidence lacks it.
    import(&storage, "pass");
    let accept = refusal(apply(&storage, "carol", acceptance("shown"), 6).expect_err("refused"));
    assert_eq!(
        accept.to_string(),
        "`shown` takes no accept now: no imported test evidence provides `t::shown`"
    );
    assert_eq!(
        node(&page(&storage, "carol"), "shown")["without_evidence"],
        serde_json::json!({"cause": "missing_evidence", "target": "t::shown"})
    );
}

#[test]
fn a_defeater_without_its_evidence_is_registered_and_its_hold_lands_on_its_lister_when_it_goes() {
    // Arrange
    let storage = project();
    let before = page(&storage, "carol");
    assert_eq!(
        before["unregistered"],
        serde_json::json!(["calc", "contrary"])
    );

    // Act: a session registers them; then the bind is taken out of the
    // source.
    let registered = apply(&storage, "carol", Operation::Register, 1).expect("registered");
    assert_eq!(registered.len(), 2);
    assert_eq!(
        page(&storage, "carol")["unregistered"],
        serde_json::json!([])
    );
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT
            .replace("        contrary,\n        calc", "        calc")
            .split("\n\nbind contrary")
            .next()
            .expect("the argument before the bind")
            .to_owned()
            + "\n\nbind calc {\n    ```\n    a calculation shows the contrary\n    ```\n    veriq: \"calc/contrary\"\n}\n",
    );

    // Assert: its hold is in force on the node that listed it.
    let after = page(&storage, "carol");
    let on_root: Vec<&str> = node(&after, "root")["holds"]
        .as_array()
        .expect("holds")
        .iter()
        .map(|hold| hold["target"].as_str().expect("a target"))
        .collect();
    assert_eq!(on_root, ["bind:contrary"]);
}

#[test]
fn a_counterclaim_without_its_evidence_that_is_dismissed_no_longer_stops_its_parent() {
    // Arrange: both counterclaims are registered and their registration
    // holds released, and the leaf is accepted; the root is not.
    let storage = project();
    registered_and_released(&storage);
    for (second, id) in [(10, "leaf"), (11, "root")] {
        // The root cannot be accepted while its counterclaims stand.
        let _ = apply(
            &storage,
            "alice",
            Operation::Accept {
                target: id.to_owned(),
                comment: None,
                until: None,
            },
            second,
        );
    }
    let standing = page(&storage, "alice");
    assert_eq!(
        node(&standing, "contrary")["status"]["state"],
        "defeater_standing"
    );

    // Act: both are dismissed, with a reason; a dismissal without one is
    // refused.
    let without_reason =
        refusal(apply(&storage, "bob", dismiss("contrary", None), 12).expect_err("refused"));
    assert_eq!(
        without_reason.to_string(),
        "a dismiss must say why: a comment is required"
    );
    for (second, id) in [(13, "contrary"), (14, "calc")] {
        let written = apply(
            &storage,
            "bob",
            dismiss(id, Some("the evidence cannot be gathered")),
            second,
        )
        .expect("a dismissal");
        assert_eq!(written[0].label(), Label::Dismiss);
    }

    // Assert: each is defeated, a record says so, and the root stands.
    let dismissed = page(&storage, "alice");
    for id in ["contrary", "calc"] {
        assert_eq!(
            node(&dismissed, id)["status"]["state"],
            "defeater_resolved",
            "{id}"
        );
    }
    assert_eq!(node(&dismissed, "root")["status"]["state"], "established");
}

#[test]
fn a_dismissal_stops_counting_once_the_evidence_is_imported_and_the_test_decides() {
    // Arrange: `contrary` dismissed while its evidence is not there.
    let storage = project();
    registered_and_released(&storage);
    apply(
        &storage,
        "bob",
        dismiss("contrary", Some("the evidence cannot be gathered")),
        10,
    )
    .expect("a dismissal");
    assert_eq!(
        node(&page(&storage, "bob"), "contrary")["status"]["state"],
        "defeater_resolved"
    );

    // Act: the evidence is imported, and the test passes: the contrary is
    // shown.
    import(&storage, "pass");

    // Assert: the dismissal was of the text without the evidence; the bind
    // now stands until it is resolved on what its test says.
    assert_eq!(
        node(&page(&storage, "bob"), "contrary")["status"]["state"],
        "defeater_standing"
    );
    // A bind of the con side whose test fails is defeated, as before, with
    // a resolved.
    import(&storage, "fail");
    apply(
        &storage,
        "bob",
        Operation::Accept {
            target: "contrary".to_owned(),
            comment: Some("the test fails".to_owned()),
            until: None,
        },
        11,
    )
    .expect("a resolved");
    assert_eq!(
        node(&page(&storage, "bob"), "contrary")["status"]["state"],
        "defeater_resolved"
    );
}

#[test]
fn a_dismissal_is_refused_where_it_does_not_apply() {
    let storage = project();
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT.replace("supporters: leaf", "supporters: leaf, shown")
            + "\nbind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::shown\"\n}\n",
    );
    let why = |target: &str, second| {
        refusal(
            apply(
                &storage,
                "bob",
                dismiss(target, Some("cannot be gathered")),
                second,
            )
            .expect_err("refused"),
        )
        .to_string()
    };

    assert!(
        why("leaf", 1).ends_with("`leaf` is no bind"),
        "{}",
        why("leaf", 1)
    );
    assert!(why("shown", 2).ends_with("`shown` is on the pro side"));
    import(&storage, "pass");
    assert!(why("contrary", 3).ends_with("`contrary` has its evidence"));
}

#[test]
fn a_hold_on_a_bind_stays_in_force_after_its_evidence_is_imported_and_only_the_same_text_is_accepted_again()
 {
    // Arrange: alice accepts the pro-side bind while its evidence is there,
    // the evidence goes, and bob holds it.
    let storage = project();
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT.replace("supporters: leaf", "supporters: leaf, shown")
            + "\nbind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::contrary\"\n}\n",
    );
    import(&storage, "pass");
    apply(
        &storage,
        "alice",
        Operation::Accept {
            target: "shown".to_owned(),
            comment: None,
            until: None,
        },
        1,
    )
    .expect("an accept");
    storage.put(Path::new(PROJECT).join("inka.toml"), manifest(false));
    apply(&storage, "bob", hold("shown", "where is the test"), 2).expect("a hold");

    // Act: the evidence is imported again.
    import(&storage, "pass");

    // Assert: bob's hold is still in force, placed while the evidence was
    // not there; the text is another now, and the hold stays on the node.
    let sent = page(&storage, "carol");
    let held = &node(&sent, "shown")["holds"][0];
    assert_eq!(held["by"]["reviewer"], "bob");
    assert_eq!(held["same_as_now"], false);
    assert_eq!(node(&sent, "shown")["status"]["state"], "blamed");

    // Released, alice's accept counts again: the same evidence is back,
    // so the text she accepted is the bind's again.
    apply(
        &storage,
        "bob",
        Operation::Release {
            hold: held["id"]
                .as_str()
                .expect("an id")
                .parse()
                .expect("an identifier"),
            comment: Some("the test is back".to_owned()),
        },
        3,
    )
    .expect("a release");
    assert_eq!(
        node(&page(&storage, "carol"), "shown")["status"]["state"],
        "established"
    );

    // An accept of the text without the evidence was never possible; one of
    // another version — the bind edited — does not count.
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        String::from_utf8(
            storage
                .get(&Path::new(PROJECT).join("argument").join("a.inka"))
                .expect("held"),
        )
        .expect("text")
        .replace("a test shows it", "a test shows it, edited"),
    );
    assert_eq!(
        node(&page(&storage, "carol"), "shown")["status"]["state"],
        "blamed"
    );
}

/// The evaluation of the project as `inka eval` gives it.
fn evaluation(storage: &InMemory) -> Evaluation {
    let reading = reading_of(storage);
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT));
    let records = records::load_with(&store, &reading, inka_core::identity::Issuers::shipped())
        .expect("the store reads");
    evaluate(
        &argument.view,
        &argument.manifest.phases,
        argument.policy.as_ref(),
        &records,
        &argument.evidence,
    )
    .expect("the argument evaluates")
}

#[test]
fn a_counterclaim_without_its_evidence_is_blamed_for_the_evidence_and_a_dismissed_one_for_nothing()
{
    // Arrange: both counterclaims registered and their holds released.
    let storage = project();
    registered_and_released(&storage);

    // Assert: each is blamed for its evidence alone. It lists nothing, but
    // a dismissal can defeat it, so it is not said that nothing could.
    let standing = evaluation(&storage);
    for (id, why) in [
        (
            "contrary",
            "the project imports no test evidence: nothing provides `t::contrary`",
        ),
        ("calc", "veriq evidence is not evaluated yet"),
    ] {
        assert_eq!(reasons_of(&standing, id), [why], "{id}");
    }

    // Arrange: both dismissed.
    for (second, id) in [(10, "contrary"), (11, "calc")] {
        apply(
            &storage,
            "bob",
            dismiss(id, Some("the evidence cannot be gathered")),
            second,
        )
        .expect("a dismissal");
    }

    // Act
    let evaluated = evaluation(&storage);

    // Assert: a dismissal that counts leaves no reason of its own: the
    // evidence it set aside is not said to be missing.
    for id in ["contrary", "calc"] {
        assert!(
            evaluated.blame.iter().all(|blame| blame.node != id),
            "{id}: {:?}",
            evaluated.blame
        );
    }
    // Held again, it is blamed for the hold and for the evidence.
    apply(
        &storage,
        "carol",
        hold("contrary", "it can be gathered"),
        12,
    )
    .expect("a hold");
    assert_eq!(
        reasons_of(&evaluation(&storage), "contrary"),
        [
            "on hold by ? carol on the command line, placed on bind:contrary: it can be gathered",
            "the project imports no test evidence: nothing provides `t::contrary`",
        ]
    );
}

/// The reasons `id` is blamed for, in the words of `inka eval`.
fn reasons_of(evaluated: &Evaluation, id: &str) -> Vec<String> {
    evaluated
        .blame
        .iter()
        .find(|blame| blame.node == id)
        .unwrap_or_else(|| panic!("`{id}` is blamed: {:?}", evaluated.blame))
        .reasons
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn an_accept_or_a_resolved_written_by_hand_on_a_bind_without_its_evidence_counts_for_nothing() {
    // Arrange: `shown`, a pro-side bind, and `contrary`, a counterclaim,
    // neither with its evidence; the registration holds released. Mallory
    // holds each, and the holds are then rewritten as the acceptance of the
    // side — as a tool other than inka could write them; inka refuses them.
    let storage = project();
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT.replace("supporters: leaf", "supporters: leaf, shown")
            + "\nbind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::shown\"\n}\n",
    );
    registered_and_released(&storage);
    apply(&storage, "mallory", hold("contrary", "written by hand"), 10).expect("a hold");
    apply(&storage, "mallory", hold("shown", "written by hand"), 11).expect("a hold");
    let file = Path::new(PROJECT).join("records").join("mallory.jsonl");
    let held = String::from_utf8(storage.get(&file).expect("the file is there")).expect("text");
    let mut forged = String::new();
    for line in held.lines() {
        let mut record: serde_json::Value = serde_json::from_str(line).expect("a record");
        record["label"] = if record["side"] == "con" {
            "resolved".into()
        } else {
            "accept".into()
        };
        forged.push_str(&record.to_string());
        forged.push('\n');
    }
    storage.put(&file, forged);

    // Act
    let sent = page(&storage, "carol");

    // Assert: neither counts. The counterclaim stands, and the bind of the
    // pro side waits for an acceptance it cannot take yet.
    assert_eq!(
        node(&sent, "contrary")["status"]["state"],
        "defeater_standing"
    );
    assert_ne!(node(&sent, "root")["status"]["state"], "established");
    assert_eq!(node(&sent, "shown")["review"]["state"], "not_accepted");
    assert_eq!(node(&sent, "contrary")["review"]["state"], "not_accepted");
}

#[test]
fn a_dismissal_is_no_judgement_of_the_reviewer_once_the_bind_is_on_the_pro_side() {
    // Arrange: bob dismisses the counterclaim, and holds it too, after
    // carol's registration hold is released; carol abstains on it.
    let storage = project();
    registered_and_released(&storage);
    apply(
        &storage,
        "bob",
        dismiss("contrary", Some("the evidence cannot be gathered")),
        10,
    )
    .expect("a dismissal");
    apply(
        &storage,
        "carol",
        Operation::Abstain {
            target: "contrary".to_owned(),
            comment: Some("not mine to judge".to_owned()),
        },
        11,
    )
    .expect("an abstain");
    assert_eq!(
        node(&page(&storage, "bob"), "contrary")["own"]["label"],
        "dismiss"
    );

    // Act: the bind, its text unchanged, moves from `defeaters:` to
    // `supporters:`: the same hash, on the pro side now.
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT.replace(
            "supporters: leaf\n    defeaters:\n        contrary,\n        calc",
            "supporters: leaf, contrary\n    defeaters:\n        calc",
        ),
    );

    // Assert: the dismissal is not bob's judgement on the pro side, so no
    // Change decision is asked of him first. Carol's abstain stays hers, on
    // either side.
    let for_bob = page(&storage, "bob");
    assert_eq!(node(&for_bob, "contrary")["side"], "pro");
    assert_eq!(node(&for_bob, "contrary").get("own"), None);
    assert_eq!(
        node(&page(&storage, "carol"), "contrary")["own"]["label"],
        "abstain"
    );
}

#[test]
fn a_dismissal_of_a_veriq_bind_no_longer_counts_past_its_deadline() {
    // Arrange: two phases, and the bind on veriq evidence toward M1; its
    // registration hold released, and dismissed in M1.
    let storage = project();
    storage.put(
        Path::new(PROJECT).join("inka.toml"),
        format!(
            "{}\n[policy]\nfile = \"project.inkapolicy\"\n",
            manifest(false)
        ),
    );
    let in_phase = |current: &str| {
        storage.put(
            Path::new(PROJECT).join("project.inkapolicy"),
            format!("phases {{ M1, M2 }}\ncurrent {current}\n"),
        );
    };
    in_phase("M1");
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT.replace(
            "veriq: \"calc/contrary\"\n}",
            "veriq: \"calc/contrary\"\n    until: M1\n}",
        ),
    );
    registered_and_released(&storage);
    apply(
        &storage,
        "bob",
        dismiss("calc", Some("the analysis cannot be run")),
        10,
    )
    .expect("a dismissal");
    assert_eq!(
        node(&page(&storage, "bob"), "calc")["status"]["state"],
        "defeater_resolved"
    );

    // Act: the project moves on to M2.
    in_phase("M2");

    // Assert: expiry is hard, for a dismissal as for any acceptance: the
    // counterclaim stands again. `inka eval` says why, the deadline first,
    // then the evidence, in the order of the queue.
    assert_eq!(
        node(&page(&storage, "bob"), "calc")["status"]["state"],
        "defeater_standing"
    );
    assert_eq!(
        reasons_of(&evaluation(&storage), "calc"),
        [
            "acceptances no longer count: the current phase is past until:M1",
            "veriq evidence is not evaluated yet",
        ]
    );
}

#[test]
fn a_dismissal_given_until_a_phase_no_longer_counts_past_it_and_is_listed_as_left_out() {
    // Arrange: two phases; the registration hold of the counterclaim is
    // released, and bob dismisses it in M1, until M1. The node has no
    // deadline of its own.
    let storage = project();
    storage.put(
        Path::new(PROJECT).join("inka.toml"),
        format!(
            "{}\n[policy]\nfile = \"project.inkapolicy\"\n",
            manifest(false)
        ),
    );
    let in_phase = |current: &str| {
        storage.put(
            Path::new(PROJECT).join("project.inkapolicy"),
            format!("phases {{ M1, M2 }}\ncurrent {current}\n"),
        );
    };
    in_phase("M1");
    registered_and_released(&storage);
    let written = apply(
        &storage,
        "bob",
        Operation::Dismiss {
            target: "contrary".to_owned(),
            comment: Some("the test cannot be run before the model is built".to_owned()),
            until: Some("M1".to_owned()),
        },
        10,
    )
    .expect("a dismissal");
    assert_eq!(written[0].label(), Label::Dismiss);
    assert_eq!(written[0].until(), Some("M1"));
    assert_eq!(
        node(&page(&storage, "bob"), "contrary")["status"]["state"],
        "defeater_resolved"
    );
    assert_eq!(evaluation(&storage).left_out, []);

    // Act: the project moves on to M2.
    in_phase("M2");

    // Assert: a dismissal counts as a resolved does, and so does its
    // `until`: the counterclaim stands again, and the record is listed.
    assert_eq!(
        node(&page(&storage, "bob"), "contrary")["status"]["state"],
        "defeater_standing"
    );
    let evaluated = evaluation(&storage);
    let [left_out] = evaluated.left_out.as_slice() else {
        panic!("one record is left out: {:?}", evaluated.left_out);
    };
    assert_eq!(
        inka_core::eval::left_out_entry(left_out),
        "dismiss by ? bob on the command line on contrary: left out by its own until:M1: the \
         current phase `M2` is past it"
    );
}

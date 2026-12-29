//! A project handed over as its files (`inka_core::files`) is presented and
//! decided on as the same project on the disk is: the same page, and the
//! same bytes written, for the fixtures of the repository.

use std::fs;
use std::path::{Path, PathBuf};

use inka_core::counting::Reviewing;
use inka_core::files::{self, Files};
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{Device, Issuers, Provider};
use inka_core::queue::QueueChoice;
use inka_core::record::Timestamp;
use inka_core::record::node::{Frontend, Record};
use inka_core::review;
use inka_core::storage::{InMemory, WorkingTree};
use inka_core::wire::{self, DecisionRequest, DecisionResponse};
use serde_json::{Value, json};

/// The record on a node that `line` is.
fn node_record(line: &str) -> Record {
    match inka_core::record::Recorded::from_line(line).expect("a record") {
        inka_core::record::Recorded::Node(record) => record,
        inka_core::record::Recorded::Part(record) => {
            panic!("a record on a node, got {record:?}")
        }
    }
}

/// The fixtures of the repository a page is compared on.
const FIXTURES: [&str; 3] = ["aocs", "dogfood", "review-loop"];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// Every file under `dir`, by its path relative to `dir` written with `/`.
fn files_of(dir: &Path) -> Files {
    fn walk(root: &Path, dir: &Path, files: &mut Files) {
        for entry in fs::read_dir(dir).expect("the directory reads") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .expect("under the root")
                    .components()
                    .map(|component| component.as_os_str().to_str().expect("a UTF-8 name"))
                    .collect::<Vec<_>>()
                    .join("/");
                files.insert(relative, fs::read(&path).expect("the file reads"));
            }
        }
    }
    let mut files = Files::new();
    walk(dir, dir, &mut files);
    files
}

/// A copy of the fixture `name` in a directory of its own.
fn copy_of(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir");
    for (path, content) in files_of(&fixture(name)) {
        let target = dir.path().join(path);
        fs::create_dir_all(target.parent().expect("a parent")).expect("the parent is made");
        fs::write(target, content).expect("the file is written");
    }
    dir
}

fn json_of(page: &wire::Page) -> Value {
    serde_json::to_value(page).expect("a page serializes")
}

fn stamp() -> Timestamp {
    "2026-12-15T09:00:00Z".parse().expect("a timestamp")
}

/// The request to accept or resolve the first target of `page`'s walk that
/// takes an acceptance, as a page asks for it.
fn acceptance_of(page: &Value) -> DecisionRequest {
    serde_json::from_value(acceptance_json(page)).expect("a request")
}

/// [`acceptance_of`] as the page sends it, before it is read.
fn acceptance_json(page: &Value) -> Value {
    let nodes = page["nodes"].as_array().expect("the nodes");
    let node = page["queue"]["walk"]
        .as_array()
        .expect("a walk")
        .iter()
        .filter_map(|id| nodes.iter().find(|node| node["id"] == *id))
        .find(|node| {
            node["view_hash"].is_string()
                && node["side"].is_string()
                && node.get("situation").is_some()
                && node.get("without_evidence").is_none()
        })
        .expect("a target that can be decided on");
    let side = node["side"].as_str().expect("a side");
    let label = if side == "con" { "resolved" } else { "accept" };
    json!({
        "target": node["id"],
        "view_hash": node["view_hash"],
        "side": side,
        "decision": {"label": label, "comment": "from the files"},
    })
}

#[test]
fn the_page_of_the_files_is_the_page_of_the_project_on_the_disk() {
    for name in FIXTURES {
        for reviewer in [None, Some("e2e")] {
            let on_disk = wire::page_chosen(
                &fixture(name),
                reviewer.map(inka_core::counting::Reviewing::unsigned),
                Issuers::shipped(),
                &QueueChoice::default(),
            );
            let of_files = files::page(
                &files_of(&fixture(name)),
                reviewer.map(Reviewing::unsigned),
                Issuers::shipped(),
                &QueueChoice::default(),
            )
            .expect("paths inside the project");
            assert_eq!(
                json_of(&of_files),
                json_of(&on_disk),
                "{name}, {reviewer:?}"
            );
        }
    }
}

#[test]
fn values_and_evidence_named_through_a_parent_are_read_as_on_the_disk() {
    // Arrange: the manifest names the values and the evidence through
    // `argument/..`, which the disk resolves.
    let dir = copy_of("dogfood");
    let manifest = dir.path().join("inka.toml");
    let text = fs::read_to_string(&manifest).expect("the manifest reads");
    let through = text
        .replace(
            r#"files = ["values.toml"]"#,
            r#"files = ["argument/../values.toml"]"#,
        )
        .replace(
            r#"files = ["evidence/test-evidence.json"]"#,
            r#"files = ["argument/./../evidence/test-evidence.json"]"#,
        );
    assert_ne!(through, text, "the manifest names both through a parent");
    fs::write(&manifest, through).expect("the manifest is written");

    // Act
    let on_disk = wire::page_chosen(
        dir.path(),
        None,
        Issuers::shipped(),
        &QueueChoice::default(),
    );
    let of_files = files::page(
        &files_of(dir.path()),
        None,
        Issuers::shipped(),
        &QueueChoice::default(),
    )
    .expect("paths inside the project");

    // Assert: the same page, and the one the fixture gives as it is, so the
    // values and the evidence were read.
    assert_eq!(json_of(&of_files), json_of(&on_disk));
    // The snapshot a page is handed has them too, under the names the core
    // resolves them to.
    let snapshot =
        files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("the project reads");
    assert!(snapshot.contains_key("values.toml"));
    assert!(snapshot.contains_key("evidence/test-evidence.json"));
    let of_snapshot = files::page(&snapshot, None, Issuers::shipped(), &QueueChoice::default())
        .expect("paths inside the project");
    assert_eq!(json_of(&of_snapshot), json_of(&on_disk));
    let as_it_is = wire::page_chosen(
        &fixture("dogfood"),
        None,
        Issuers::shipped(),
        &QueueChoice::default(),
    );
    assert_eq!(json_of(&of_files)["nodes"], json_of(&as_it_is)["nodes"]);
}

#[test]
fn a_parent_above_the_project_names_none_of_its_files() {
    // Arrange: a values file named above the project, which the files do not
    // hold whatever is there on a disk.
    let mut files = files_of(&fixture("aocs"));
    let manifest = String::from_utf8(files["inka.toml"].clone()).expect("UTF-8");
    let above = manifest.replace(
        r#"files = ["values.toml"]"#,
        r#"files = ["../aocs/values.toml"]"#,
    );
    assert_ne!(above, manifest);
    files.insert("inka.toml".to_owned(), above.into_bytes());

    // Act
    let page = files::page(&files, None, Issuers::shipped(), &QueueChoice::default())
        .expect("paths inside the project");

    // Assert: the project is rejected, as one whose values file is missing,
    // where the files as they are present.
    let missing = {
        let mut files = files_of(&fixture("aocs"));
        let manifest = String::from_utf8(files["inka.toml"].clone()).expect("UTF-8");
        files.insert(
            "inka.toml".to_owned(),
            manifest
                .replace(r#"files = ["values.toml"]"#, r#"files = ["gone.toml"]"#)
                .into_bytes(),
        );
        files::page(&files, None, Issuers::shipped(), &QueueChoice::default())
            .expect("paths inside the project")
    };
    let as_they_are = files::page(
        &files_of(&fixture("aocs")),
        None,
        Issuers::shipped(),
        &QueueChoice::default(),
    )
    .expect("paths inside the project");
    assert_eq!(json_of(&page)["kind"], "rejected");
    assert_eq!(json_of(&missing)["kind"], "rejected");
    assert_eq!(json_of(&as_they_are)["kind"], "argument");
}

#[test]
fn a_decision_on_the_files_writes_what_it_writes_on_the_disk() {
    let dir = copy_of("aocs");
    let files = files_of(dir.path());
    let page = json_of(
        &files::page(
            &files,
            Some(Reviewing::unsigned("e2e")),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let request = acceptance_of(&page);

    let decided = files::decide(
        &files,
        "e2e",
        request.clone(),
        stamp(),
        Issuers::shipped(),
        None,
    )
    .expect("inside");
    let on_disk = wire::decide(
        dir.path(),
        "e2e",
        request,
        stamp(),
        Issuers::shipped(),
        None,
    );

    assert!(
        matches!(on_disk, DecisionResponse::Recorded { .. }),
        "{on_disk:?}"
    );
    assert_eq!(decided.response, on_disk);
    let written = files_of(dir.path());
    // The lock the disk's writer takes is not a file of the project.
    let changed: Files = written
        .into_iter()
        .filter(|(path, content)| path != ".inka.lock" && files.get(path) != Some(content))
        .collect();
    assert!(!changed.is_empty());
    assert_eq!(decided.writes, changed);
}

#[test]
fn a_decision_made_in_the_browser_names_the_browser_and_writes_what_serve_writes_otherwise() {
    // Arrange
    let dir = copy_of("aocs");
    let files = files_of(dir.path());
    let page = json_of(
        &files::page(
            &files,
            Some(Reviewing::unsigned("e2e")),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let request = acceptance_of(&page);

    // Act
    let served = files::decide(
        &files,
        "e2e",
        request.clone(),
        stamp(),
        Issuers::shipped(),
        None,
    )
    .expect("inside");
    let browsed = files::decide_in(
        &files,
        "e2e",
        request,
        stamp(),
        Issuers::shipped(),
        None,
        Frontend::Browser,
    )
    .expect("inside");

    // Assert: the same file is written, and its new line differs only in
    // the front end it names.
    assert!(matches!(
        browsed.response,
        DecisionResponse::Recorded { .. }
    ));
    let paths = |decided: &files::Decided| decided.writes.keys().cloned().collect::<Vec<_>>();
    assert_eq!(paths(&browsed), paths(&served));
    let line = |decided: &files::Decided| -> Value {
        let (_, content) = decided.writes.iter().next().expect("a file written");
        let text = String::from_utf8(content.clone()).expect("UTF-8");
        serde_json::from_str(text.lines().last().expect("a line")).expect("a record")
    };
    let (mut in_browser, mut in_serve) = (line(&browsed), line(&served));
    assert_eq!(in_browser["frontend"], "browser");
    assert_eq!(in_serve["frontend"], "serve");
    for record in [&mut in_browser, &mut in_serve] {
        let fields = record.as_object_mut().expect("an object");
        fields.remove("frontend");
        fields.remove("id");
    }
    assert_eq!(in_browser, in_serve);
}

#[test]
fn a_session_started_in_the_browser_names_the_browser_in_its_holds() {
    // Arrange
    let dir = holds_with_a_new_defeater();
    let files = files_of(dir.path());

    // Act
    let started = files::start_in(
        &files,
        "e2e",
        &stamp(),
        Issuers::shipped(),
        None,
        Frontend::Browser,
    )
    .expect("paths inside the project");

    // Assert
    assert!(!started.holds.is_empty(), "a defeater to register");
    for content in started.writes.values() {
        let text = String::from_utf8(content.clone()).expect("UTF-8");
        for line in text.lines().filter(|line| line.contains("\"frontend\"")) {
            let record: Value = serde_json::from_str(line).expect("a record");
            if record["timestamp"] == stamp().to_string() {
                assert_eq!(record["frontend"], "browser", "{line}");
            }
        }
    }
}

#[test]
fn a_refused_decision_on_the_files_writes_nothing() {
    let files = files_of(&fixture("aocs"));
    let page = json_of(
        &files::page(
            &files,
            Some(Reviewing::unsigned("e2e")),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let mut request = acceptance_of(&page);
    request.view_hash = Some(format!("sha256:{}", "0".repeat(64)));

    let decided =
        files::decide(&files, "e2e", request, stamp(), Issuers::shipped(), None).expect("inside");

    assert_eq!(decided.response, DecisionResponse::Changed);
    assert!(decided.writes.is_empty());
}

/// iwata's device, valid on 2026-12-15.
fn iwata_s_device() -> Device {
    let key = test_issuer::device_key(3);
    let certificate = Grant {
        reviewer: "iwata",
        provider: Provider::GitHub,
        account: "1001",
        display_name: "Iwata Satoru",
        // 2026-12-15T00:00:00Z up to 2026-12-16T00:00:00Z.
        valid_after: 1_797_292_800,
        valid_before: 1_797_379_200,
    }
    .issue(key.public_key(), &test_issuer::current());
    Device::new(key, certificate, Issuers::shipped(), 1_797_292_800).expect("the device signs")
}

#[test]
fn a_session_under_a_certificate_alone_decides_as_the_device_does_and_the_key_completes_it() {
    let device = iwata_s_device();
    let certified = Device::certified(
        device.certificate().clone(),
        Issuers::shipped(),
        1_797_292_800,
    )
    .expect("the certificate holds");
    assert!(!certified.signs());
    let dir = copy_of("aocs");
    let files = files_of(dir.path());

    // The page of the session, from the files, is the page of the device's
    // session on the disk.
    let of_files = json_of(
        &files::page(
            &files,
            Some(Reviewing::signed(certified.signer())),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let on_disk = json_of(&wire::page_chosen(
        dir.path(),
        Some(Reviewing::signed(device.signer())),
        Issuers::shipped(),
        &QueueChoice::default(),
    ));
    assert_eq!(of_files, on_disk);

    let request = acceptance_of(&of_files);
    let decided = files::decide(
        &files,
        "iwata",
        request.clone(),
        stamp(),
        Issuers::shipped(),
        Some(&certified),
    )
    .expect("inside");
    let signed_on_disk = wire::decide(
        dir.path(),
        "iwata",
        request,
        stamp(),
        Issuers::shipped(),
        Some(&device),
    );
    assert!(
        matches!(signed_on_disk, DecisionResponse::Recorded { .. }),
        "{signed_on_disk:?}"
    );
    assert_eq!(
        serde_json::to_value(&decided.response).expect("JSON"),
        serde_json::to_value(&signed_on_disk).expect("JSON"),
        "the response names the same record"
    );

    let (path, addressed) = decided.writes.iter().next().expect("one file written");
    let line = std::str::from_utf8(addressed)
        .expect("UTF-8")
        .lines()
        .last()
        .expect("a line");
    let record = node_record(line);
    let signature = record.signature().expect("addressed to the key");
    assert_eq!(signature.key_id, device.key_id());
    assert_eq!(signature.sig, inka_core::identity::UNSIGNED_SIG);
    let signed = device.sign(record.fields()).expect("the key signs");
    assert_eq!(signed.id(), record.id(), "signing keeps the identifier");

    let on_disk = fs::read_to_string(dir.path().join(path)).expect("the record file");
    assert_eq!(
        serde_json::to_string(&signed).expect("a record serializes"),
        on_disk.lines().last().expect("a line")
    );
}

#[test]
fn a_certificate_alone_drafts_nothing_under_issuers_that_did_not_give_it() {
    // Arrange: the device is made under the shipped issuer keys, and the
    // decision is asked under none.
    let device = iwata_s_device();
    let certified = Device::certified(
        device.certificate().clone(),
        Issuers::shipped(),
        1_797_292_800,
    )
    .expect("the certificate holds");
    let dir = copy_of("aocs");
    let files = files_of(dir.path());
    let page = json_of(
        &files::page(
            &files,
            Some(Reviewing::signed(certified.signer())),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );

    // Act
    let decided = files::decide(
        &files,
        "iwata",
        acceptance_of(&page),
        stamp(),
        &Issuers::none(),
        Some(&certified),
    )
    .expect("inside");

    // Assert: refused, as the device that signs is, and nothing drafted.
    assert!(
        !matches!(decided.response, DecisionResponse::Recorded { .. }),
        "{:?}",
        decided.response
    );
    assert!(decided.writes.is_empty(), "{:?}", decided.writes);
}

#[test]
fn a_session_under_a_certificate_alone_started_once_returns_its_registrations() {
    // Arrange
    let device = iwata_s_device();
    let certified = Device::certified(
        device.certificate().clone(),
        Issuers::shipped(),
        1_797_292_800,
    )
    .expect("the certificate holds");
    let dir = holds_with_a_new_defeater_and_a_new_place();

    // Act: the start that does not ask to pause.
    let started = review::start_session(
        &WorkingTree::new(dir.path()),
        dir.path(),
        "iwata",
        Some(&certified),
        Frontend::Serve,
        &stamp(),
        Issuers::shipped(),
    );

    // Assert: it stops after the registrations, which it returns, instead of
    // failing on reading its own drafts back.
    let started = started.expect("the session starts");
    assert_ne!(started, []);
    assert!(started.iter().all(|record| !record.covering), "{started:?}");
}

#[test]
fn a_certificate_alone_registers_a_defeater_whose_hold_rule_keeps_signed_holds() {
    // Arrange: a project whose policy keeps only signed holds
    // on its defeater, which no record registers.
    let files: Files = [
        (
            "inka.toml",
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        ),
        (
            "project.inkapolicy",
            "phases { draft, pdr }\ncurrent pdr\n\nhold doubt {\n    only: signed\n}\n",
        ),
        (
            "argument/main.inka",
            "objective root {\n    ```\n    the claim\n    ```\n    supporters: cell\n    \
             defeaters: doubt\n}\n\nfiat cell {\n    ```\n    the cell\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n",
        ),
    ]
    .into_iter()
    .map(|(path, content)| (path.to_owned(), content.as_bytes().to_vec()))
    .collect();
    let device = iwata_s_device();
    let certified = Device::certified(
        device.certificate().clone(),
        Issuers::shipped(),
        1_797_292_800,
    )
    .expect("the certificate holds");

    // Act: a session without a device, one under the certificate alone,
    // and one of the device that signs.
    let start = |device: Option<&Device>| {
        files::start(&files, "iwata", &stamp(), Issuers::shipped(), device)
            .expect("paths inside the project")
    };
    let unsigned = start(None);
    let drafted = start(Some(&certified));
    let signed = start(Some(&device));

    // Assert: the rule leaves the unsigned hold out, so it is not written;
    // the draft is held to the rule as the record its key will sign, and is
    // registered as the device registers it.
    assert_eq!(unsigned.failed, None);
    assert_eq!(unsigned.holds, []);
    assert_eq!(signed.failed, None);
    assert_eq!(
        signed
            .holds
            .iter()
            .map(|hold| hold.target.as_str())
            .collect::<Vec<_>>(),
        ["fiat:doubt"]
    );
    assert_eq!(drafted.failed, None);
    assert_eq!(drafted.holds, signed.holds);
    assert!(drafted.more);

    // What is drafted is the record, waiting
    // for its signature; signed by the key, it is the line the device
    // writes.
    let lines = |started: &files::Started| -> Vec<String> {
        String::from_utf8(started.writes["records/iwata.jsonl"].clone())
            .expect("UTF-8")
            .lines()
            .map(str::to_owned)
            .collect()
    };
    let completed: Vec<String> = lines(&drafted)
        .iter()
        .map(|line| {
            let draft = inka_core::record::node_from_line(line)
                .expect("a record")
                .expect("on a node");
            assert_eq!(
                draft.signature().expect("a signature").sig,
                inka_core::identity::UNSIGNED_SIG
            );
            serde_json::to_string(&device.sign_record(&draft).expect("the key signs"))
                .expect("a record serializes")
        })
        .collect();
    assert_eq!(completed, lines(&signed));
}

#[test]
fn a_repeat_under_a_certificate_alone_must_say_why_as_one_by_the_key_must() {
    let device = iwata_s_device();
    let certified = Device::certified(
        device.certificate().clone(),
        Issuers::shipped(),
        1_797_292_800,
    )
    .expect("the certificate holds");
    let dir = copy_of("aocs");
    let page = json_of(&wire::page_chosen(
        dir.path(),
        Some(Reviewing::signed(device.signer())),
        Issuers::shipped(),
        &QueueChoice::default(),
    ));
    // The first acceptance, signed by the key.
    let first = wire::decide(
        dir.path(),
        "iwata",
        acceptance_of(&page),
        stamp(),
        Issuers::shipped(),
        Some(&device),
    );
    assert!(
        matches!(first, DecisionResponse::Recorded { .. }),
        "{first:?}"
    );

    // The same acceptance again, a minute later and with no comment.
    let mut again = acceptance_json(&page);
    again["decision"]["comment"] = Value::Null;
    let again: DecisionRequest = serde_json::from_value(again).expect("a request");
    let later: Timestamp = "2026-12-15T09:01:00Z".parse().expect("a timestamp");

    let by_the_key = wire::decide(
        dir.path(),
        "iwata",
        again.clone(),
        later.clone(),
        Issuers::shipped(),
        Some(&device),
    );
    let files = files_of(dir.path());
    let under_the_certificate = files::decide(
        &files,
        "iwata",
        again,
        later,
        Issuers::shipped(),
        Some(&certified),
    )
    .expect("inside");
    let refusal = serde_json::to_value(&by_the_key).expect("JSON");
    assert_eq!(refusal["comment_required"], true, "{refusal}");
    assert_eq!(
        serde_json::to_value(&under_the_certificate.response).expect("JSON"),
        refusal,
        "both sessions refuse the repeat for the same reason"
    );
    assert!(under_the_certificate.writes.is_empty());
}

#[test]
fn the_unsigned_record_signed_with_the_key_is_the_record_the_key_writes() {
    let device = iwata_s_device();
    let dir = copy_of("aocs");
    let files = files_of(dir.path());
    let page = json_of(
        &files::page(
            &files,
            Some(Reviewing::unsigned("iwata")),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let request = acceptance_of(&page);

    let decided = files::decide(
        &files,
        "iwata",
        request.clone(),
        stamp(),
        Issuers::shipped(),
        None,
    )
    .expect("inside");
    let signed_on_disk = wire::decide(
        dir.path(),
        "iwata",
        request,
        stamp(),
        Issuers::shipped(),
        Some(&device),
    );
    assert!(
        matches!(signed_on_disk, DecisionResponse::Recorded { .. }),
        "{signed_on_disk:?}"
    );

    let (path, unsigned) = decided.writes.iter().next().expect("one file written");
    let unsigned_line = std::str::from_utf8(unsigned)
        .expect("UTF-8")
        .lines()
        .last()
        .expect("a line");
    let record = node_record(unsigned_line);
    assert!(record.signature().is_none());
    let mut fields = record.fields();
    fields.signature = None;
    let signed = device.sign(fields).expect("the key signs");

    let on_disk = fs::read_to_string(dir.path().join(path)).expect("the record file");
    let signed_line = on_disk.lines().last().expect("a line");
    assert_eq!(
        serde_json::to_string(&signed).expect("a record serializes"),
        signed_line
    );

    // The fields of a signed record keep its signature: built again from
    // them, it is the same line.
    let read = node_record(signed_line);
    assert!(read.signature().is_some());
    let again = Record::new(read.fields()).expect("the fields make a record");
    assert_eq!(again.signature(), read.signature());
    assert_eq!(
        serde_json::to_string(&again).expect("a record serializes"),
        signed_line
    );
}

#[test]
fn a_path_outside_the_project_is_refused() {
    let mut files = files_of(&fixture("aocs"));
    let page = json_of(
        &files::page(
            &files,
            Some(Reviewing::unsigned("e2e")),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let request = acceptance_of(&page);
    files.insert("../escape".to_owned(), Vec::new());

    assert!(files::page(&files, None, Issuers::shipped(), &QueueChoice::default()).is_err());
    assert!(files::decide(&files, "e2e", request, stamp(), Issuers::shipped(), None).is_err());
}

/// A copy of the fixture of the Web UI's end-to-end tests `name`, in a
/// directory of its own.
fn copy_of_e2e(name: &str) -> tempfile::TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../web/e2e/fixtures")
        .join(name);
    let dir = tempfile::tempdir().expect("a temp dir");
    for (path, content) in files_of(&source) {
        let target = dir.path().join(path);
        fs::create_dir_all(target.parent().expect("a parent")).expect("the parent is made");
        fs::write(target, content).expect("the file is written");
    }
    dir
}

/// A copy of the fixture `holds` of the Web UI's end-to-end tests with a
/// second defeater on its root, which no record registers.
fn holds_with_a_new_defeater() -> tempfile::TempDir {
    let dir = copy_of_e2e("holds");
    let file = dir.path().join("argument/review.inka");
    let text = fs::read_to_string(&file).expect("the argument reads");
    let more = text.replace("defeaters: doubt\n", "defeaters: doubt, worry\n")
        + "\nfiat worry {\n    ```\n    The ground may not last.\n    ```\n}\n";
    assert_ne!(more, text);
    fs::write(&file, more).expect("the argument is written");
    dir
}

/// [`holds_with_a_new_defeater`], with `ground`, which a hold of the
/// fixture holds under the root, listed under a second objective too: a
/// place that hold does not reach, beside a defeater no record registers.
fn holds_with_a_new_defeater_and_a_new_place() -> tempfile::TempDir {
    let dir = holds_with_a_new_defeater();
    let file = dir.path().join("argument/review.inka");
    let text = fs::read_to_string(&file).expect("the argument reads");
    let more = text.clone()
        + "\nobjective other {\n    ```\n    Another claim holds.\n    ```\n    supporters: ground\n}\n";
    assert_ne!(more, text);
    fs::write(&file, more).expect("the argument is written");
    dir
}

/// Every file of `dir` that differs from `before`, by path, but the lock
/// file a write on the disk leaves.
fn changed_on_disk(dir: &Path, before: &Files) -> Files {
    files_of(dir)
        .into_iter()
        .filter(|(path, content)| path != ".inka.lock" && before.get(path) != Some(content))
        .collect()
}

#[test]
fn the_start_of_a_session_on_the_files_writes_what_it_writes_on_the_disk() {
    let mut placed = 0;
    for dir in [copy_of("review-loop"), holds_with_a_new_defeater()] {
        // Arrange
        let files = files_of(dir.path());

        // Act
        let started = files::start(&files, "e2e", &stamp(), Issuers::shipped(), None)
            .expect("paths inside the project");
        let on_disk = review::start_session(
            &WorkingTree::new(dir.path()),
            dir.path(),
            "e2e",
            None,
            Frontend::Serve,
            &stamp(),
            Issuers::shipped(),
        )
        .expect("the session starts on the disk");

        // Assert: the same holds, and the same bytes written.
        assert_eq!(started.failed, None);
        assert_eq!(started.holds.len(), on_disk.len());
        for (hold, record) in started.holds.iter().zip(&on_disk) {
            assert_eq!(hold.covering, record.covering);
            assert_eq!(hold.target, record.record.target().to_string());
        }
        assert_eq!(started.writes, changed_on_disk(dir.path(), &files));
        placed += started.holds.len();

        // A second start on what was written places nothing.
        let mut after = files.clone();
        after.extend(started.writes);
        let again = files::start(&after, "e2e", &stamp(), Issuers::shipped(), None)
            .expect("paths inside the project");
        assert_eq!(again.failed, None, "the second start starts");
        assert!(
            again.holds.is_empty() && again.writes.is_empty(),
            "{again:?}"
        );
    }
    assert!(placed > 0, "a fixture has a defeater to register");
}

#[test]
fn a_start_under_a_certificate_alone_covers_on_the_start_made_again() {
    // Arrange
    let device = iwata_s_device();
    let certified = Device::certified(
        device.certificate().clone(),
        Issuers::shipped(),
        1_797_292_800,
    )
    .expect("the certificate holds");
    let dir = holds_with_a_new_defeater_and_a_new_place();
    let files = files_of(dir.path());
    let start = |files: &Files| {
        files::start(
            files,
            "iwata",
            &stamp(),
            Issuers::shipped(),
            Some(&certified),
        )
        .expect("paths inside the project")
    };
    // What the key would make of what the certificate alone wrote.
    let signed = |writes: &Files| -> Files {
        writes
            .iter()
            .map(|(path, written)| {
                if !path.starts_with("records/") || path.starts_with("records/views/") {
                    return (path.clone(), written.clone());
                }
                let lines: Vec<String> = std::str::from_utf8(written)
                    .expect("UTF-8")
                    .lines()
                    .map(|line| {
                        let record = node_record(line);
                        if record.signature().is_some_and(|signature| {
                            signature.sig == inka_core::identity::UNSIGNED_SIG
                        }) {
                            serde_json::to_string(
                                &device.sign(record.fields()).expect("the key signs"),
                            )
                            .expect("a record serializes")
                        } else {
                            line.to_owned()
                        }
                    })
                    .collect();
                (path.clone(), format!("{}\n", lines.join("\n")).into_bytes())
            })
            .collect()
    };

    // Act: the first start registers, and stops.
    let first = start(&files);
    assert_eq!(first.failed, None);
    assert!(first.more, "{first:?}");
    assert!(first.holds.iter().all(|hold| !hold.covering), "{first:?}");
    assert_ne!(first.holds, []);
    let mut after = files.clone();
    after.extend(signed(&first.writes));

    // The start made again places the covering hold, and is done.
    let second = start(&after);
    assert_eq!(second.failed, None);
    assert!(!second.more, "{second:?}");
    assert!(second.holds.iter().any(|hold| hold.covering), "{second:?}");
    after.extend(signed(&second.writes));

    // Assert: what the two starts wrote, signed by the key, is what the
    // device writes in one.
    review::start_session(
        &WorkingTree::new(dir.path()),
        dir.path(),
        "iwata",
        Some(&device),
        Frontend::Serve,
        &stamp(),
        Issuers::shipped(),
    )
    .expect("the session starts on the disk");
    let on_disk = changed_on_disk(dir.path(), &files);
    for (path, content) in &on_disk {
        assert_eq!(after.get(path), Some(content), "{path}");
    }
}

#[test]
fn a_start_names_the_file_it_appends_to_as_the_store_it_writes_through_has_it() {
    // Arrange: a store that holds the approver's file under another spelling,
    // in memory only, so that the disk has nothing to say about it.
    let dir = holds_with_a_new_defeater();
    let root = Path::new("project");
    let storage = InMemory::new();
    for (path, content) in files_of(dir.path()) {
        storage.put(root.join(path), content);
    }
    storage.put(root.join("records/E2E.jsonl"), Vec::new());

    // Act
    let started = review::start_session(
        &storage,
        root,
        "e2e",
        None,
        Frontend::Serve,
        &stamp(),
        Issuers::shipped(),
    )
    .expect("the session starts");

    // Assert: the file named is the one written.
    assert!(!started.is_empty(), "a defeater to register");
    for record in &started {
        assert_eq!(record.file, "records/E2E.jsonl");
    }
    let written = storage.all();
    assert_ne!(written[&root.join("records/E2E.jsonl")], Vec::<u8>::new());
    assert!(!written.contains_key(&root.join("records/e2e.jsonl")));
}

#[test]
fn a_start_under_a_certificate_alone_signed_by_the_key_is_what_the_device_writes() {
    // Arrange
    let device = iwata_s_device();
    let certified = Device::certified(
        device.certificate().clone(),
        Issuers::shipped(),
        1_797_292_800,
    )
    .expect("the certificate holds");
    let dir = holds_with_a_new_defeater();
    let files = files_of(dir.path());

    // Act
    let started = files::start(
        &files,
        "iwata",
        &stamp(),
        Issuers::shipped(),
        Some(&certified),
    )
    .expect("paths inside the project");
    review::start_session(
        &WorkingTree::new(dir.path()),
        dir.path(),
        "iwata",
        Some(&device),
        Frontend::Serve,
        &stamp(),
        Issuers::shipped(),
    )
    .expect("the session starts on the disk");

    // Assert: the start stops after the registrations, whose records the
    // key has yet to sign; each line, signed by the key, is the line the
    // device wrote.
    assert_ne!(started.holds, []);
    assert_eq!(started.failed, None);
    assert!(started.more, "the start is to be made again once signed");
    let on_disk = changed_on_disk(dir.path(), &files);
    assert_eq!(
        started.writes.keys().collect::<Vec<_>>(),
        on_disk.keys().collect::<Vec<_>>()
    );
    for (path, written) in &started.writes {
        if !path.starts_with("records/") || path.starts_with("records/views/") {
            assert_eq!(written, &on_disk[path], "{path}");
            continue;
        }
        let signed: Vec<String> = std::str::from_utf8(written)
            .expect("UTF-8")
            .lines()
            .map(|line| {
                let record = node_record(line);
                if record
                    .signature()
                    .is_some_and(|signature| signature.sig == inka_core::identity::UNSIGNED_SIG)
                {
                    serde_json::to_string(&device.sign(record.fields()).expect("the key signs"))
                        .expect("a record serializes")
                } else {
                    line.to_owned()
                }
            })
            .collect();
        let expected: Vec<&str> = std::str::from_utf8(&on_disk[path])
            .expect("UTF-8")
            .lines()
            .collect();
        assert_eq!(signed, expected, "{path}");
    }

    // Made again on what was written, signed, the start has nothing left.
    let mut after = files.clone();
    after.extend(on_disk);
    let again = files::start(
        &after,
        "iwata",
        &stamp(),
        Issuers::shipped(),
        Some(&certified),
    )
    .expect("paths inside the project");
    assert_eq!(again.failed, None);
    assert_eq!(again.holds, []);
    assert!(!again.more);
    assert_eq!(again.writes, Files::new());
}

#[test]
fn the_snapshot_of_a_fixture_gives_the_page_of_the_disk_and_its_state_travels_back() {
    use inka_core::storage::{ReadState, Storage, WorkingTree};

    for name in FIXTURES {
        let dir = fixture(name);
        let tree = WorkingTree::new(&dir);
        let snapshot = files::snapshot(&tree, &dir).expect("the project reads");
        assert!(snapshot.contains_key("inka.toml"), "{name}");
        let of_snapshot = json_of(
            &files::page(
                &snapshot,
                Some(Reviewing::unsigned("e2e")),
                Issuers::shipped(),
                &QueueChoice::default(),
            )
            .expect("inside"),
        );
        let on_disk = json_of(&wire::page_chosen(
            &dir,
            Some(Reviewing::unsigned("e2e")),
            Issuers::shipped(),
            &QueueChoice::default(),
        ));
        assert_eq!(of_snapshot, on_disk, "{name}");

        let state = tree.state();
        assert!(!state.is_empty(), "{name}");
        let wire = state.to_wire(&dir);
        let text = serde_json::to_string(&wire).expect("a state serializes");
        let back = ReadState::from_wire(
            &serde_json::from_str(&text).expect("a state deserializes"),
            &dir,
        )
        .expect("a state of the project");
        assert_eq!(back, state, "{name}");
    }
}

#[test]
fn a_state_that_names_a_path_outside_the_project_or_no_digest_is_refused() {
    use inka_core::storage::{ReadState, WireState};

    let dir = fixture("aocs");
    for wire in [
        r#"{"files":{"../inka.toml":null},"directories":{}}"#,
        r#"{"files":{"inka.toml":"abc"},"directories":{}}"#,
        r#"{"files":{},"directories":{"records":[{"name":"../x","kind":"file"}]}}"#,
        r#"{"files":{},"directories":{"records":[{"name":"x","kind":"socket"}]}}"#,
    ] {
        let wire: WireState = serde_json::from_str(wire).expect("the form of a state");
        assert!(ReadState::from_wire(&wire, &dir).is_err(), "{wire:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_snapshot_hands_over_nothing_a_link_takes_outside_and_enters_a_directory_once() {
    use std::os::unix::fs::symlink;

    // Arrange: a file outside the project, linked from the argument; a
    // `.git` file linked likewise; and a directory linked to itself.
    let dir = copy_of("aocs");
    let outside = tempfile::tempdir().expect("a temp dir");
    fs::write(outside.path().join("secret.inka"), "fiat secret {}\n").expect("written");
    symlink(
        outside.path().join("secret.inka"),
        dir.path().join("argument/secret.inka"),
    )
    .expect("a link");
    fs::create_dir_all(dir.path().join(".git")).expect("a .git directory");
    fs::write(dir.path().join(".git/config.inka"), "fiat config {}\n").expect("written");
    symlink(
        dir.path().join(".git/config.inka"),
        dir.path().join("argument/config.inka"),
    )
    .expect("a link");
    symlink(
        dir.path().join("argument"),
        dir.path().join("argument/again"),
    )
    .expect("a link");

    // Act
    let snapshot =
        files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("the project reads");

    // Assert
    assert!(!snapshot.contains_key("argument/secret.inka"));
    assert!(!snapshot.contains_key("argument/config.inka"));
    assert!(
        snapshot
            .keys()
            .all(|name| !name.starts_with("argument/again/")),
        "{:?}",
        snapshot.keys().collect::<Vec<_>>()
    );
    assert!(snapshot.keys().any(|name| name.starts_with("argument/")));
}

#[cfg(unix)]
#[test]
fn a_file_of_the_project_that_cannot_be_read_fails_the_snapshot() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = copy_of("aocs");
    let argument = fs::read_dir(dir.path().join("argument"))
        .expect("the argument lists")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "inka")
        })
        .expect("an argument file");
    fs::set_permissions(&argument, fs::Permissions::from_mode(0o000)).expect("permissions");
    if fs::read(&argument).is_ok() {
        // Run as a user every file is readable to: nothing to test.
        return;
    }

    let snapshot = files::snapshot(&WorkingTree::new(dir.path()), dir.path());

    fs::set_permissions(&argument, fs::Permissions::from_mode(0o644)).expect("permissions");
    let failure = snapshot.expect_err("a file that is there and cannot be read");
    assert!(
        Path::new(&failure.path)
            .extension()
            .is_some_and(|e| e == "inka"),
        "{failure}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_utf_8_makes_a_state_no_write_is_made_from() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    use inka_core::storage::{ReadState, Storage, WireStateError};

    let dir = copy_of("aocs");
    fs::write(dir.path().join(OsStr::from_bytes(b"name-\xff.txt")), "").expect("written");
    let tree = WorkingTree::new(dir.path());
    files::snapshot(&tree, dir.path()).expect("the project reads");

    let wire = tree.state().to_wire(dir.path());
    assert!(wire.unrepresentable.is_some(), "{wire:?}");
    assert!(matches!(
        ReadState::from_wire(&wire, dir.path()),
        Err(WireStateError::Unrepresentable(_))
    ));
}

#[test]
fn a_listing_covers_the_creation_of_a_file_and_not_the_replacement_of_one() {
    use inka_core::storage::{ReadState, WireEntry, WireState};

    let root = Path::new("/project");
    let mut wire = WireState::default();
    wire.directories.insert(
        "records/views".to_owned(),
        Some(vec![WireEntry {
            name: "seen.json".to_owned(),
            kind: "file".to_owned(),
        }]),
    );
    wire.files
        .insert("records/views/read.json".to_owned(), Some("0".repeat(64)));
    let state = ReadState::from_wire(&wire, root).expect("a state");

    let views = root.join("records/views");
    // Listed and absent: made there, which the listing would show.
    assert!(state.covers(&views.join("new.json")));
    // Read: its bytes are what the write is conditional on.
    assert!(state.covers(&views.join("read.json")));
    // Listed as there, its bytes never read: not covered.
    assert!(!state.covers(&views.join("seen.json")));
}

#[cfg(unix)]
#[test]
fn a_pipe_named_as_an_argument_file_fails_the_snapshot_without_waiting() {
    let dir = copy_of("aocs");
    let pipe = dir.path().join("argument/pipe.inka");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());

    let failure = files::snapshot(&WorkingTree::new(dir.path()), dir.path())
        .expect_err("a pipe that is there is not left out");

    assert!(failure.path.ends_with("pipe.inka"), "{failure}");
}

#[cfg(unix)]
#[test]
fn a_directory_a_scan_entered_through_a_link_is_still_scanned_by_another() {
    use std::os::unix::fs::symlink;

    let dir = copy_of("review-loop");
    let plain = files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("reads");
    symlink(
        dir.path().join("records"),
        dir.path().join("argument/archive"),
    )
    .expect("a link");

    let linked = files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("reads");

    let records = |files: &Files| {
        files
            .keys()
            .filter(|name| name.starts_with("records/"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_ne!(records(&plain), Vec::<String>::new());
    assert_eq!(records(&linked), records(&plain));
}

#[cfg(unix)]
#[test]
fn a_named_file_a_link_takes_elsewhere_before_dot_dot_fails_the_snapshot() {
    use std::os::unix::fs::symlink;

    let dir = copy_of("aocs");
    fs::create_dir_all(dir.path().join("nested/deeper")).expect("made");
    fs::write(dir.path().join("nested/values.toml"), "other = \"x\"\n").expect("written");
    symlink(dir.path().join("nested/deeper"), dir.path().join("alias")).expect("a link");
    let manifest = fs::read_to_string(dir.path().join("inka.toml")).expect("read");
    fs::write(
        dir.path().join("inka.toml"),
        manifest.replace(
            "files = [\"values.toml\"]",
            "files = [\"alias/../values.toml\"]",
        ),
    )
    .expect("written");

    let failure = files::snapshot(&WorkingTree::new(dir.path()), dir.path())
        .expect_err("the page would read another file than the core");

    assert!(failure.path.ends_with("alias/../values.toml"), "{failure}");

    // Through a plain directory, `..` leads where it does by name.
    fs::write(
        dir.path().join("inka.toml"),
        manifest.replace(
            "files = [\"values.toml\"]",
            "files = [\"argument/../values.toml\"]",
        ),
    )
    .expect("written");
    let snapshot = files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("reads");
    assert!(snapshot.contains_key("values.toml"));
}

#[test]
fn a_named_file_inside_the_project_by_an_absolute_path_fails_the_snapshot() {
    let dir = copy_of("aocs");
    let manifest = fs::read_to_string(dir.path().join("inka.toml")).expect("read");
    let absolute = dir.path().join("values.toml");
    fs::write(
        dir.path().join("inka.toml"),
        manifest.replace(
            "files = [\"values.toml\"]",
            &format!("files = [{}]", toml_string(&absolute.display().to_string())),
        ),
    )
    .expect("written");

    let failure = files::snapshot(&WorkingTree::new(dir.path()), dir.path())
        .expect_err("the page cannot name a file by an absolute path");

    assert!(
        failure.message.contains("relative to the project"),
        "{failure}"
    );

    // One outside the project is left out, as before.
    let outside = tempfile::tempdir().expect("a directory");
    fs::write(outside.path().join("values.toml"), "x = \"1\"\n").expect("written");
    fs::write(
        dir.path().join("inka.toml"),
        manifest.replace(
            "files = [\"values.toml\"]",
            &format!(
                "files = [{}]",
                toml_string(&outside.path().join("values.toml").display().to_string())
            ),
        ),
    )
    .expect("written");
    let snapshot = files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("reads");
    assert!(!snapshot.keys().any(|name| name.ends_with("values.toml")));
}

#[cfg(unix)]
#[test]
fn a_name_a_link_takes_elsewhere_after_the_snapshot_is_no_longer_bound() {
    use std::os::unix::fs::symlink;

    let dir = copy_of("aocs");
    fs::create_dir_all(dir.path().join("nested/deeper")).expect("made");
    fs::write(dir.path().join("nested/values.toml"), "other = \"x\"\n").expect("written");
    fs::create_dir(dir.path().join("alias")).expect("made");
    let manifest = fs::read_to_string(dir.path().join("inka.toml")).expect("read");
    fs::write(
        dir.path().join("inka.toml"),
        manifest.replace(
            "files = [\"values.toml\"]",
            "files = [\"alias/../values.toml\"]",
        ),
    )
    .expect("written");
    files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("reads");
    assert!(files::names_still_bound(dir.path()).is_ok());

    // The directory becomes a link to a deeper one: `..` now leads to
    // another values file on the disk than the page read.
    fs::remove_dir(dir.path().join("alias")).expect("removed");
    symlink(dir.path().join("nested/deeper"), dir.path().join("alias")).expect("a link");

    assert!(files::names_still_bound(dir.path()).is_err());
}

/// `text` as a TOML basic string.
fn toml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The files a page that reads a project file by file fetches: those the
/// snapshot of the same project on the disk hands a page.
fn wanted_of(dir: &Path) -> Vec<String> {
    let all = files_of(dir);
    let paths: Vec<String> = all.keys().cloned().collect();
    files::wanted(all.get("inka.toml").map(Vec::as_slice), &paths).expect("the names resolve")
}

/// What a listing of `paths` wants, with the manifest `manifest`.
fn wanted_from(manifest: &str, paths: &[&str]) -> Result<Vec<String>, files::SnapshotError> {
    let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
    files::wanted(Some(manifest.as_bytes()), &paths)
}

#[test]
fn a_listing_wants_the_root_policies_and_every_argument_file_below_the_argument() {
    // Arrange: a policy at the root and one below it, and an argument file
    // in a directory of the argument.
    let paths = [
        "inka.toml",
        "root.inkapolicy",
        "nested/inner.inkapolicy",
        "argument/top.inka",
        "argument/nested/example.inka",
        "argument/notes.txt",
    ];

    // Act
    let wanted = wanted_from("", &paths).expect("nothing to refuse");

    // Assert: exactly the root policy and the argument files.
    assert_eq!(
        wanted,
        [
            "argument/nested/example.inka",
            "argument/top.inka",
            "inka.toml",
            "root.inkapolicy",
        ]
    );
}

#[test]
fn a_listing_refuses_a_parent_after_a_name_that_is_no_directory_of_it() {
    // Arrange: `alias` is a link, which a listing leaves out, and `missing`
    // is not there; `argument/..` is a directory of the listing.
    let paths = [
        "inka.toml",
        "values.toml",
        "argument/a.inka",
        "nested/deeper/x.txt",
    ];
    let dogfood =
        fs::read_to_string(fixture("dogfood").join("inka.toml")).expect("the manifest reads");
    let manifest = |name: &str| {
        dogfood.replace(
            r#"files = ["values.toml"]"#,
            &format!(r#"files = ["{name}"]"#),
        )
    };

    // Act & Assert
    for name in [
        "alias/../values.toml",
        "missing/../values.toml",
        "nested/deeper/x.txt/../../values.toml",
    ] {
        let error = wanted_from(&manifest(name), &paths).expect_err(name);
        assert!(
            error.to_string().contains("name the file without `..`"),
            "{name}: {error}"
        );
    }
    let wanted =
        wanted_from(&manifest("argument/../values.toml"), &paths).expect("a directory before `..`");
    assert!(wanted.contains(&"values.toml".to_owned()));
}

#[test]
fn a_listing_of_the_project_wants_the_files_the_snapshot_hands_a_page() {
    for name in FIXTURES {
        // Arrange: every file of the fixture, as a tree lists them.
        let dir = fixture(name);

        // Act
        let wanted = wanted_of(&dir);

        // Assert: the very files the snapshot of the project on the disk
        // has, with the images of the figures, which a page asks for once
        // it has the argument files the listing names.
        let snapshot = files::snapshot(&WorkingTree::new(&dir), &dir).expect("the project reads");
        let mut with_images = wanted.clone();
        with_images.extend(files::figure_files(&snapshot));
        with_images.sort();
        assert_eq!(
            with_images,
            snapshot.keys().cloned().collect::<Vec<_>>(),
            "the fixture {name}"
        );
        if name == "aocs" {
            assert_eq!(files::figure_files(&snapshot), ["figures/wheel-layout.svg"]);
            assert!(!wanted.contains(&"figures/wheel-layout.svg".to_owned()));
        }
    }
}

#[test]
fn a_listing_wants_what_the_manifest_names_through_a_parent_and_not_outside() {
    // Arrange: the manifest names the values through `argument/..`, and an
    // evidence file above the project and one by an absolute path.
    let dir = copy_of("dogfood");
    let manifest = dir.path().join("inka.toml");
    let text = fs::read_to_string(&manifest).expect("the manifest reads");
    let through = text
        .replace(
            r#"files = ["values.toml"]"#,
            r#"files = ["argument/../values.toml"]"#,
        )
        .replace(
            r#"files = ["evidence/test-evidence.json"]"#,
            r#"files = ["../outside.json", "/abs/evidence.json", "evidence/test-evidence.json"]"#,
        );
    fs::write(&manifest, through).expect("the manifest is written");
    fs::write(dir.path().join("notes.txt"), "not the project's").expect("written");

    // Act
    let wanted = wanted_of(dir.path());

    // Assert
    assert!(wanted.contains(&"values.toml".to_owned()));
    assert!(wanted.contains(&"evidence/test-evidence.json".to_owned()));
    assert!(
        !wanted
            .iter()
            .any(|path| path.contains("outside") || path.contains("abs"))
    );
    assert!(!wanted.contains(&"notes.txt".to_owned()));
}

#[test]
fn the_check_of_one_step_finds_a_line_a_parent_holds_and_the_tip_lacks() {
    // Arrange: a parent holds two lines; the tip, and the project read from
    // it, hold the second only.
    let files_with = |lines: &str| -> Files {
        Files::from([("records/alice.jsonl".to_owned(), lines.as_bytes().to_vec())])
    };
    let parent = files::Committed {
        files: files_with("{\"a\":1}\n{\"b\":2}\n"),
        links: Vec::new(),
    };
    let tip = files::Committed {
        files: files_with("{\"b\":2}\n"),
        links: Vec::new(),
    };

    // Act
    let missing = files::history_check(&tip.files, &tip, &[("1a2b3c4".to_owned(), parent)])
        .expect("paths inside the project");

    // Assert: the line, by its number in the parent and the parent's id,
    // and the file as the repository names it, relative to the project and
    // with `/` on every platform.
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(
        missing[0].starts_with("records/alice.jsonl: "),
        "{missing:?}"
    );
    assert!(missing[0].contains("line 1"), "{missing:?}");
    assert!(missing[0].contains("1a2b3c4"), "{missing:?}");
}

#[test]
fn the_check_of_one_step_is_of_the_records_alone_and_says_nothing_of_the_versions_of_a_policy() {
    // Arrange: a project as a page reads it, with the store of
    // its tip and of the parent of the tip, which holds a line the tip
    // lacks. A page hands over what the commits hold under the store of
    // records alone: no manifest, no policy file.
    let store = |lines: &str| -> Files {
        Files::from([("records/alice.jsonl".to_owned(), lines.as_bytes().to_vec())])
    };
    let parent = files::Committed {
        files: store("{\"a\":1}\n{\"b\":2}\n"),
        links: Vec::new(),
    };
    let tip = files::Committed {
        files: store("{\"b\":2}\n"),
        links: Vec::new(),
    };
    let read_as = |manifest: &str| -> Files {
        let mut files = tip.files.clone();
        files.insert("inka.toml".to_owned(), manifest.as_bytes().to_vec());
        files
    };
    let with_a_policy = read_as(WITH_A_POLICY);
    let without_a_policy = read_as(WITHOUT_A_POLICY);
    let parents = [("1a2b3c4".to_owned(), parent)];

    // Act
    let with_one =
        files::history_check(&with_a_policy, &tip, &parents).expect("paths inside the project");
    let without_one =
        files::history_check(&without_a_policy, &tip, &parents).expect("paths inside the project");

    // Assert: the record lines are compared in both, and that is all that
    // is returned: what a page lists as missing records holds no line
    // about the versions of the policy, which this check does not make.
    assert_eq!(
        without_one,
        [
            "records/alice.jsonl: line 1 of parent commit 1a2b3c4 is missing from HEAD and from \
             the working tree"
        ]
    );
    assert_eq!(with_one, without_one);
}

/// A manifest that names a policy file, and one that names none.
const WITH_A_POLICY: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
                             [policy]\nfile = \"project.inkapolicy\"\n";
const WITHOUT_A_POLICY: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n";

#[test]
fn the_check_of_one_step_does_not_take_a_link_at_the_stored_versions_for_one_of_the_records() {
    // Arrange: a branch whose commits hold a symbolic link at
    // `records/policies`, and every record line. A page hands over no
    // manifest of a commit, so which of them has a policy is not known
    // here.
    let held = files::Committed {
        files: Files::from([("records/alice.jsonl".to_owned(), b"{\"a\":1}\n".to_vec())]),
        links: vec!["records/policies".to_owned()],
    };
    let with_a_linked_view = files::Committed {
        links: vec!["records/policies".to_owned(), "records/views".to_owned()],
        ..held.clone()
    };
    let read_as = |manifest: &str| -> Files {
        let mut files = held.files.clone();
        files.insert("inka.toml".to_owned(), manifest.as_bytes().to_vec());
        files
    };
    let parents = [("1a2b3c4".to_owned(), held.clone())];

    // Act
    let without_one = files::history_check(&read_as(WITHOUT_A_POLICY), &held, &parents)
        .expect("paths inside the project");
    let with_one = files::history_check(&read_as(WITH_A_POLICY), &held, &parents)
        .expect("paths inside the project");
    let with_a_view =
        files::history_check(&read_as(WITHOUT_A_POLICY), &with_a_linked_view, &parents)
            .expect("paths inside the project");

    // Assert: the directory of the stored versions is no part of the
    // records, in a project with a policy or without one, and the check
    // holds. A link
    // at a directory of the records is still named.
    assert_eq!(without_one, [] as [&str; 0]);
    assert_eq!(with_one, [] as [&str; 0]);
    assert_eq!(
        with_a_view,
        [
            "records/views: a symbolic link in HEAD: a directory of records committed as a \
             symbolic link cannot be checked against the history; commit the directory itself"
        ]
    );
}

#[test]
fn the_check_of_one_step_compares_the_tip_with_the_project_read_apart() {
    // Arrange: the tip and its parent hold the same line; the project as
    // read, with what is held on top, lacks it.
    let line = "{\"a\":1}\n";
    let committed = files::Committed {
        files: Files::from([("records/alice.jsonl".to_owned(), line.as_bytes().to_vec())]),
        links: Vec::new(),
    };
    let read = Files::from([("records/alice.jsonl".to_owned(), Vec::new())]);

    // Act
    let missing = files::history_check(
        &read,
        &committed,
        &[("1a2b3c4".to_owned(), committed.clone())],
    )
    .expect("paths inside the project");

    // Assert: what HEAD holds is missing from what was read, and only that.
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(
        missing[0].starts_with("records/alice.jsonl: "),
        "{missing:?}"
    );
    assert!(missing[0].contains("of HEAD"), "{missing:?}");
}

#[test]
fn the_check_of_one_step_reports_a_record_file_committed_as_a_link() {
    // Arrange: the tip holds the record file as a symbolic link.
    let tip = files::Committed {
        files: Files::new(),
        links: vec!["records/alice.jsonl".to_owned()],
    };

    // Act
    let missing = files::history_check(&Files::new(), &tip, &[]).expect("paths inside the project");

    // Assert
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(
        missing[0].starts_with("records/alice.jsonl: "),
        "{missing:?}"
    );
    assert!(
        missing[0].contains("a symbolic link in HEAD"),
        "{missing:?}"
    );
}

#[test]
fn the_check_of_one_step_refuses_a_path_outside_the_project_in_any_input() {
    let outside = |path: &str| files::Committed {
        files: Files::from([(path.to_owned(), b"{}\n".to_vec())]),
        links: Vec::new(),
    };
    let link = |path: &str| files::Committed {
        files: Files::new(),
        links: vec![path.to_owned()],
    };
    let fine = files::Committed::default();
    for bad in [
        "../records/a.jsonl",
        "/records/a.jsonl",
        "records//a.jsonl",
        "",
    ] {
        // In the tip's files and links.
        assert!(
            files::history_check(&Files::new(), &outside(bad), &[]).is_err(),
            "{bad}"
        );
        assert!(
            files::history_check(&Files::new(), &link(bad), &[]).is_err(),
            "{bad}"
        );
        // In a parent's files and links.
        assert!(
            files::history_check(&Files::new(), &fine, &[("p".to_owned(), outside(bad))]).is_err(),
            "{bad}"
        );
        assert!(
            files::history_check(&Files::new(), &fine, &[("p".to_owned(), link(bad))]).is_err(),
            "{bad}"
        );
        // In the project as read.
        let read = Files::from([(bad.to_owned(), Vec::new())]);
        assert!(files::history_check(&read, &fine, &[]).is_err(), "{bad}");
    }
}

#[test]
fn the_check_of_one_step_holds_when_the_tip_keeps_what_its_parent_holds() {
    // Arrange
    let files = Files::from([(
        "records/alice.jsonl".to_owned(),
        b"{\"a\":1}\n{\"b\":2}\n".to_vec(),
    )]);
    let parent = files::Committed {
        files: Files::from([("records/alice.jsonl".to_owned(), b"{\"a\":1}\n".to_vec())]),
        links: Vec::new(),
    };
    let tip = files::Committed {
        files: files.clone(),
        links: Vec::new(),
    };

    // Act
    let missing = files::history_check(&files, &tip, &[("1a2b3c4".to_owned(), parent)])
        .expect("paths inside the project");

    // Assert
    assert!(missing.is_empty(), "{missing:?}");
}

// --- Figures ---------------------------------------------------------------

const FIGURE_SVG: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>";

/// A project whose `leaf` refers to a figure and, through it, to a term of
/// the namespace `aocs`.
fn project_with_a_figure() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let put = |path: &str, content: &str| {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(path, content).expect("the file is written");
    };
    put(
        "inka.toml",
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    );
    put(
        "argument/a.inka",
        "objective root {\n```\nThe claim\n```\nsupporters: leaf\n}\n\n\
         fiat leaf {\n```\nAs in {@layout}\n```\n}\n\n\
         figure layout {\n```\nOf each {@aocs::rw}.\n```\nname: \"Figure 1\"\n\
         file: \"figures/../figures/layout.svg\"\n}\n\n\
         figure gone {\n```\nNot there.\n```\nname: \"Figure 2\"\nfile: \"figures/gone.png\"\n}\n\n\
         figure outside {\n```\nOutside.\n```\nname: \"Figure 3\"\nfile: \"../out.png\"\n}\n",
    );
    put(
        "argument/aocs/terms.inka",
        "term rw {\n```\nA flywheel.\n```\nname: \"reaction wheel\"\n}\n",
    );
    put("figures/layout.svg", FIGURE_SVG);
    put("figures/unused.svg", FIGURE_SVG);
    dir
}

#[test]
fn the_image_files_of_the_figures_are_named_from_the_argument_files() {
    // Arrange
    let dir = project_with_a_figure();

    // Act: whether a file is there is not looked at; a path that leads
    // outside the project is left out.
    let named = files::figure_files(&files_of(dir.path()));

    // Assert
    assert_eq!(named, ["figures/gone.png", "figures/layout.svg"]);
}

#[test]
fn the_snapshot_hands_over_the_image_of_every_figure_and_no_other_image() {
    // Arrange
    let dir = project_with_a_figure();

    // Act
    let snapshot =
        files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("the project reads");

    // Assert: the image that is there, under the name it resolves to.
    let paths: Vec<&str> = snapshot.keys().map(String::as_str).collect();
    assert_eq!(
        paths,
        [
            "argument/a.inka",
            "argument/aocs/terms.inka",
            "figures/layout.svg",
            "inka.toml",
        ]
    );
    assert_eq!(snapshot["figures/layout.svg"], FIGURE_SVG.as_bytes());
}

#[test]
fn the_snapshot_hands_over_no_more_of_an_image_than_tells_that_it_is_too_large() {
    // Arrange: the image of the figure is three times the limit.
    let dir = project_with_a_figure();
    let limit = inka_core::items::MAX_IMAGE_BYTES;
    fs::write(dir.path().join("figures/layout.svg"), vec![b' '; 3 * limit])
        .expect("the image is written");

    // Act
    let snapshot =
        files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("the project reads");
    let page = json_of(
        &files::page(&snapshot, None, Issuers::shipped(), &QueueChoice::default())
            .expect("paths inside the project"),
    );

    // Assert: one byte past the limit, which the page says is too large.
    assert_eq!(snapshot["figures/layout.svg"].len(), limit + 1);
    let messages: Vec<&str> = page["findings"]
        .as_array()
        .expect("the findings")
        .iter()
        .filter_map(|finding| finding["message"].as_str())
        .collect();
    assert!(
        messages.contains(
            &"the file of the figure is larger than 5 MiB: `figures/../figures/layout.svg`"
        ),
        "{messages:?}"
    );
}

#[test]
fn a_project_with_a_figure_is_presented_from_its_snapshot_as_on_the_disk() {
    // Arrange: the figures whose files are not there are taken out, so
    // that the project loads.
    let dir = project_with_a_figure();
    let path = dir.path().join("argument/a.inka");
    let text = fs::read_to_string(&path).expect("the argument reads");
    let cut = text.find("figure gone").expect("the figure is there");
    fs::write(&path, &text[..cut]).expect("the argument is written");

    // Act
    let snapshot =
        files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("the project reads");
    let of_files = files::page(&snapshot, None, Issuers::shipped(), &QueueChoice::default())
        .expect("paths inside the project");
    let on_disk = wire::page_chosen(
        dir.path(),
        None,
        Issuers::shipped(),
        &QueueChoice::default(),
    );

    // Assert: the same page, and on it the figure with the digest of its
    // image and the term its caption reaches.
    let page = json_of(&of_files);
    assert_eq!(page, json_of(&on_disk));
    assert_eq!(page["kind"], "argument", "{page}");
    let leaf = page["nodes"]
        .as_array()
        .expect("the nodes")
        .iter()
        .find(|node| node["id"] == "leaf")
        .expect("the node is on the page");
    assert_eq!(leaf["local"]["description"], "As in Figure 1");
    assert_eq!(leaf["local"]["references"], json!([0]));
    let items = leaf["local"]["items"].as_array().expect("the items");
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0]["id"], "layout");
    assert_eq!(items[0]["figure"]["path"], "figures/layout.svg");
    assert_eq!(items[0]["figure"]["media_type"], "image/svg+xml");
    assert_eq!(items[1]["id"], "aocs::rw");
    assert_eq!(items[1]["figure"], Value::Null);
}

#[test]
fn a_figure_whose_image_was_not_handed_over_is_said_to_be_missing() {
    // Arrange
    let dir = project_with_a_figure();

    // Act: the snapshot leaves out the image that is not there.
    let snapshot =
        files::snapshot(&WorkingTree::new(dir.path()), dir.path()).expect("the project reads");
    let page = json_of(
        &files::page(&snapshot, None, Issuers::shipped(), &QueueChoice::default())
            .expect("paths inside the project"),
    );

    // Assert
    assert_eq!(page["kind"], "rejected", "{page}");
    let messages: Vec<&str> = page["findings"]
        .as_array()
        .expect("the findings")
        .iter()
        .filter_map(|finding| finding["message"].as_str())
        .collect();
    assert!(
        messages.contains(&"the file of the figure is missing: `figures/gone.png`"),
        "{messages:?}"
    );
}

#[test]
fn a_preview_puts_in_the_display_names_of_the_items_as_the_block_would_read() {
    // Arrange
    let dir = project_with_a_figure();
    let files = files_of(dir.path());
    let preview = |text: &str, namespace: Option<&str>| {
        let request = wire::PreviewRequest {
            text: text.to_owned(),
            namespace: namespace.map(str::to_owned),
        };
        let of_files = files::preview(&files, &request).expect("paths inside the project");
        assert_eq!(of_files, wire::preview(dir.path(), &request));
        serde_json::to_value(&of_files).expect("a preview is JSON")
    };

    // Act: at the root, and as a block of the namespace `aocs` reads it.
    let at_the_root = preview("  see {@layout} and each {@aocs::rw}\n", None);
    let in_aocs = preview("each {@rw} of {@::layout}", Some("aocs"));
    let undefined = preview("a {@rw} of {$no_value} on {@root}", None);

    // Assert
    assert_eq!(
        at_the_root,
        json!({"outcome": "rendered", "text": "see Figure 1 and each reaction wheel"})
    );
    assert_eq!(
        in_aocs,
        json!({"outcome": "rendered", "text": "each reaction wheel of Figure 1"})
    );
    assert_eq!(
        undefined,
        json!({"outcome": "undefined", "messages": [
            "undefined item `rw`",
            "undefined variable `no_value`",
            "`root` is a node, not an item: `{@id}` refers to a term, a figure or a table",
        ]})
    );
}

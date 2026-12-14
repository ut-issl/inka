//! A project handed over as its files (`inka_core::files`) is presented and
//! decided on as the same project on the disk is: the same page, and the
//! same bytes written, for the fixtures of the repository.

use std::fs;
use std::path::{Path, PathBuf};

use inka_core::files::{self, Files};
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{Device, Issuers, Provider};
use inka_core::queue::QueueChoice;
use inka_core::record::Timestamp;
use inka_core::record::v2::Record;
use inka_core::wire::{self, DecisionRequest, DecisionResponse};
use serde_json::{Value, json};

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
    serde_json::from_value(json!({
        "target": node["id"],
        "view_hash": node["view_hash"],
        "side": side,
        "decision": {"label": label, "comment": "from the files"},
    }))
    .expect("a request")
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
                reviewer,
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
fn a_decision_on_the_files_writes_what_it_writes_on_the_disk() {
    let dir = copy_of("aocs");
    let files = files_of(dir.path());
    let page = json_of(
        &files::page(
            &files,
            Some("e2e"),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let request = acceptance_of(&page);

    let decided =
        files::decide(&files, "e2e", request.clone(), stamp(), Issuers::shipped()).expect("inside");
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
fn a_refused_decision_on_the_files_writes_nothing() {
    let files = files_of(&fixture("aocs"));
    let page = json_of(
        &files::page(
            &files,
            Some("e2e"),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let mut request = acceptance_of(&page);
    request.view_hash = Some(format!("sha256:{}", "0".repeat(64)));

    let decided =
        files::decide(&files, "e2e", request, stamp(), Issuers::shipped()).expect("inside");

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
fn the_unsigned_record_signed_with_the_key_is_the_record_the_key_writes() {
    let device = iwata_s_device();
    let dir = copy_of("aocs");
    let files = files_of(dir.path());
    let page = json_of(
        &files::page(
            &files,
            Some("iwata"),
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
    let record = Record::from_line(unsigned_line).expect("an unsigned record");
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
}

#[test]
fn a_path_outside_the_project_is_refused() {
    let mut files = files_of(&fixture("aocs"));
    let page = json_of(
        &files::page(
            &files,
            Some("e2e"),
            Issuers::shipped(),
            &QueueChoice::default(),
        )
        .expect("inside"),
    );
    let request = acceptance_of(&page);
    files.insert("../escape".to_owned(), Vec::new());

    assert!(files::page(&files, None, Issuers::shipped(), &QueueChoice::default()).is_err());
    assert!(files::decide(&files, "e2e", request, stamp(), Issuers::shipped()).is_err());
}

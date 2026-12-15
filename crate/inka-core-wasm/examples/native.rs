//! What the native build of the core computes from the fixtures, written
//! where the vitest suites compare the Wasm build with it.
//!
//! `cargo run -p inka-core-wasm --example native -- <out>` writes, under
//! `<out>`, for each fixture of [`FIXTURES`]:
//!
//! - `<fixture>/fixture`: the path of the fixture from the root of the
//!   repository;
//! - `<fixture>/page-<reviewer>.json`: the page for no reviewer (`-`) and
//!   for `e2e`, as [`inka_core::files::page`] gives it;
//! - `<fixture>/decide-<case>/request.json`, `response.json` and
//!   `writes/<path>`: a decision of `e2e` on the first target of the walk
//!   that takes an acceptance (`accepted`), and the same decision on a hash
//!   that is not current (`outdated`), at [`TIMESTAMP`], as
//!   [`inka_core::files::decide`] gives it. A fixture with no such target
//!   has no decision.
//!
//! The Wasm build is handed the same files and the same requests, and must
//! answer the same bytes. Nothing is checked in: both sides are computed
//! from the fixtures on each run, so neither can drift from them unseen.

use std::fs;
use std::path::{Path, PathBuf};

use inka_core::files::{self, Files};
use inka_core::identity::Issuers;
use inka_core::queue::QueueChoice;
use serde_json::{Value, json};

/// The fixtures, by their path from the root of the repository.
const FIXTURES: [&str; 5] = [
    "tests/fixtures/aocs",
    "tests/fixtures/dogfood",
    "tests/fixtures/review-loop",
    "web/e2e/fixtures/format-2",
    "web/e2e/fixtures/hostile",
];

/// The time every decision is recorded at.
const TIMESTAMP: &str = "2026-12-15T09:00:00Z";

/// The reviewer of the pages and the approver of the decisions.
const REVIEWER: &str = "e2e";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every file under `dir`, by its path relative to `dir` written with `/`.
fn files_of(dir: &Path) -> Files {
    fn walk(root: &Path, dir: &Path, files: &mut Files) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .expect("the directory reads")
            .map(|entry| entry.expect("an entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .expect("under the root")
                    .components()
                    .map(|part| part.as_os_str().to_str().expect("a UTF-8 name"))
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

/// The request to accept or resolve the first target of the walk of `page`
/// that takes one, as a page sends it; `None` when no target does.
fn acceptance_of(page: &Value) -> Option<Value> {
    let nodes = page["nodes"].as_array()?;
    let node = page["queue"]["walk"]
        .as_array()?
        .iter()
        .filter_map(|id| nodes.iter().find(|node| node["id"] == *id))
        .find(|node| {
            node["view_hash"].is_string()
                && node["side"].is_string()
                && node.get("situation").is_some()
                && node.get("without_evidence").is_none()
        })?;
    let side = node["side"].as_str()?;
    let label = if side == "con" { "resolved" } else { "accept" };
    Some(json!({
        "target": node["id"],
        "view_hash": node["view_hash"],
        "side": side,
        "decision": {"label": label, "comment": "made by the native build"},
    }))
}

fn write(path: &Path, content: &[u8]) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
    fs::write(path, content).expect("the file is written");
}

fn decide(files: &Files, request: &str, out: &Path) {
    let decided = files::decide(
        files,
        REVIEWER,
        serde_json::from_str(request).expect("a request"),
        TIMESTAMP.parse().expect("a timestamp"),
        Issuers::shipped(),
    )
    .expect("paths inside the project");
    write(&out.join("request.json"), request.as_bytes());
    let response = serde_json::to_string(&decided.response).expect("a response serializes");
    write(&out.join("response.json"), response.as_bytes());
    for (path, content) in &decided.writes {
        write(&out.join("writes").join(path), content);
    }
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).expect("the directory to write to"));
    for fixture in FIXTURES {
        let files = files_of(&repository().join(fixture));
        let name = Path::new(fixture)
            .file_name()
            .expect("a name")
            .to_str()
            .expect("UTF-8");
        let dir = out.join(name);
        write(&dir.join("fixture"), fixture.as_bytes());
        for (reviewer, file) in [(None, "page--.json"), (Some(REVIEWER), "page-e2e.json")] {
            let page = files::page(
                &files,
                reviewer,
                Issuers::shipped(),
                &QueueChoice::default(),
            )
            .expect("paths inside the project");
            let text = serde_json::to_string(&page).expect("a page serializes");
            write(&dir.join(file), text.as_bytes());
        }
        let page: Value = serde_json::from_slice(
            &fs::read(dir.join("page-e2e.json")).expect("the page was written"),
        )
        .expect("JSON");
        if let Some(request) = acceptance_of(&page) {
            decide(&files, &request.to_string(), &dir.join("decide-accepted"));
            let mut outdated = request;
            outdated["view_hash"] = json!(format!("sha256:{}", "0".repeat(64)));
            decide(&files, &outdated.to_string(), &dir.join("decide-outdated"));
        }
    }
}

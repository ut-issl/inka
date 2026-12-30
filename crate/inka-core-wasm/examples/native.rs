//! What the native build of the core computes from the fixtures, written
//! where the vitest suites compare the Wasm build with it.
//!
//! `cargo run -p inka-core-wasm --example native -- <out>` writes, under
//! `<out>`, for each fixture of [`FIXTURES`]:
//!
//! - `<fixture>/fixture`: the path of the fixture from the root of the
//!   repository, or its absolute path when it is outside the repository;
//! - `<fixture>/page-<reviewer>.json`: the page for no reviewer (`-`) and
//!   for `e2e`, as [`inka_core::files::page`] gives it;
//! - `<fixture>/decide-<case>/request.json`, `response.json` and
//!   `writes/<path>`: a decision of `e2e` on the first target of the walk
//!   that takes an acceptance (`accepted`), and the same decision on a hash
//!   that is not current (`outdated`), at [`TIMESTAMP`], as
//!   [`inka_core::files::decide`] gives it. A fixture with no such target
//!   has no decision.
//!
//! - `<fixture>/decide-keyed/…`: the same decision made by a session that
//!   holds the key of [`certificate`] itself, so its records are signed: what
//!   a key held outside the core, signing the drafts of `decide-signed`, must
//!   make byte for byte. The key is `device_key(3)`, of the seed of 32 bytes
//!   `3`.
//! - `<fixture>/page-iwata-signed.json`: the page of the session that signs
//!   under [`certificate`], whose line is in `certificate`;
//! - `<fixture>/page-chosen.json`: the page of `e2e` with the queue as
//!   [`CHOICE`] arranges it, the choice being in `choice.json`;
//! - `<fixture>/preview.json`: the text of `preview.txt` ([`PREVIEW`]) as a
//!   new block of the namespace in `preview-namespace` would read;
//! - `<fixture>/figure-files.json`: the image files its figures name;
//! - `<fixture>/decide-signed/…`: the decision of `accepted`, made by the
//!   session under [`certificate`], whose records carry the key id and the
//!   certificate and `-` for `sig`.
//!
//! - `<fixture>/start-e2e/started.json` and `writes/<path>`: the start of a
//!   session of `e2e` at [`TIMESTAMP`], as [`inka_core::files::start`]
//!   gives it, and `<fixture>/start-signed/…` the start of the session
//!   under [`certificate`].
//!
//! Besides, `<out>/files/certificate-untrusted` certifies the key of
//! [`certificate`] under a key that is no issuer key, and
//! `<out>/files/certificate-expired` under the test issuer key but no longer
//! valid at [`TIMESTAMP`]: a record drafted under either must not be
//! completed, though the key's signature over it verifies.
//!
//! `<out>/files/records/` holds the records of a session that signs, which
//! no fixture of [`FIXTURES`] has: `draft`, a record on a node drafted under
//! [`certificate`] by the session that holds the certificate alone;
//! `signed`, the same record signed by the session that holds the key; and
//! `part-draft`, a record on a part of the policy with the `sig` of a draft,
//! which no key a browser holds signs: the key on the device of `inka
//! serve` does.
//!
//! `<out>/files/part/` holds a decision on a part of the policy of
//! [`WITH_A_POLICY`], whose path is in `fixture`: `request.json`; under
//! `drafted/`, `response.json` and `writes/<path>` as the session that
//! holds [`certificate`] alone gives them — the draft of the record, its
//! `sig` `-`, and the version of the policy it stores — and under `keyed/`
//! the same as the session that holds the key gives them, the record
//! signed.
//!
//! Besides the fixtures of the repository, [`NEW_DEFEATER`] is written
//! under `<out>/files/` and computed as the others: `holds` with a
//! defeater no record registers, so that a start places a hold. So is
//! [`ITEMS`], a project whose nodes refer to a term, a figure and a table.
//!
//! The Wasm build is handed the same files and the same requests, and must
//! answer the same bytes. Nothing is checked in: both sides are computed
//! from the fixtures on each run, so neither can drift from them unseen.

use std::fs;
use std::path::{Path, PathBuf};

use inka_core::counting::Reviewing;
use inka_core::files::{self, Files};
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{Device, Issuers, Provider};
use inka_core::queue::{QueueChoice, QueueOrder, StateFilter};
use serde_json::{Value, json};

/// The fixtures, by their path from the root of the repository.
const FIXTURES: [&str; 5] = [
    "tests/fixtures/aocs",
    "tests/fixtures/dogfood",
    "tests/fixtures/review-loop",
    "web/e2e/fixtures/holds",
    "web/e2e/fixtures/hostile",
];

/// A project with a policy, for the decision on a part.
const WITH_A_POLICY: &str = "web/e2e/fixtures/policy";

/// The fixture made here: `holds` with a defeater no record registers,
/// written under `<out>/files/` by this name.
const NEW_DEFEATER: &str = "holds-new-defeater";

/// The other fixture made here: a project whose nodes refer to a term, a
/// figure and a table, written under `<out>/files/` by this name, so that
/// the item table of a local view, the digest of an image and a decision on
/// a node that reaches items are compared too.
const ITEMS: &str = "items";

/// The argument of [`ITEMS`].
const ITEMS_ARGUMENT: &str = "\
objective root {
    ```
    The satellite points
    ```
    supporters: wheels, budget_ok
}

fiat wheels {
    ```
    Each {@rw} is mounted as in {@aocs::layout}, and each {@rw} keeps its margin
    ```
}

fiat budget_ok {
    ```
    The {@budget} closes
    ```
}

// As the supplier names it.
term rw #aocs {
    ```
    A flywheel, see {@aocs::layout}.
    ```
    name: \"reaction wheel\"
}

table budget {
    ```
    | wheel | margin |
    | ----- | ------ |
    | 1     | 30 %   |
    ```
    name: \"momentum budget\"
}
";

/// The argument file of [`ITEMS`] in the namespace `aocs`.
const ITEMS_FIGURE: &str = "\
figure layout {
    ```
    The pyramid layout of the four wheels, sized by the {@::budget}.
    ```
    name: \"Figure 1\"
    file: \"figures/layout.svg\"
}
";

/// The image of the figure of [`ITEMS`].
const ITEMS_IMAGE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 4\"><path d=\"M0 4L2 0L4 4Z\"/></svg>\n";

/// The text of `preview.json` of [`ITEMS`], written in the namespace
/// `aocs`.
const ITEMS_PREVIEW: &str = "The {@layout} leaves no room for a {@::rw} and a {@no_such_item}";

/// The time every decision is recorded at.
const TIMESTAMP: &str = "2026-12-15T09:00:00Z";

/// The reviewer of the pages and the approver of the decisions.
const REVIEWER: &str = "e2e";

/// The reviewer of the session that signs.
const SIGNER: &str = "iwata";

/// The queue choice of `page-chosen.json`, as a page sends it.
const CHOICE: &str = r#"{"state":["not-accepted","on-hold"],"tag":[],"namespace":[],"order":"id"}"#;

/// The text of `preview.json`.
const PREVIEW: &str = "A defeater of {$no_such_value}, written in the browser";

/// The certificate of [`SIGNER`]'s device, given by a test issuer key and
/// valid at any time, as one OpenSSH line.
fn certificate() -> String {
    let key = test_issuer::device_key(3);
    let mut certificate = Grant {
        reviewer: SIGNER,
        provider: Provider::GitHub,
        account: "1001",
        display_name: "Iwata Satoru",
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::current());
    certificate.set_comment("");
    certificate.to_openssh().expect("a certificate line")
}

/// A certificate of the key of [`certificate`] for [`SIGNER`], valid from
/// `valid_after` to `valid_before`, issued by `issuer`, as one OpenSSH line.
fn certificate_by(issuer: &ssh_key::PrivateKey, valid_after: u64, valid_before: u64) -> String {
    let key = test_issuer::device_key(3);
    let mut certificate = Grant {
        reviewer: SIGNER,
        provider: Provider::GitHub,
        account: "1001",
        display_name: "Iwata Satoru",
        valid_after,
        valid_before,
    }
    .issue(key.public_key(), issuer);
    certificate.set_comment("");
    certificate.to_openssh().expect("a certificate line")
}

/// The device of [`SIGNER`] that holds the key of [`certificate`] itself,
/// held valid at [`TIMESTAMP`].
fn keyed() -> Device {
    Device::new(
        test_issuer::device_key(3),
        inka_core::identity::certificate_of(&certificate(), Issuers::shipped())
            .expect("the certificate holds"),
        Issuers::shipped(),
        // 2026-12-15T09:00:00Z.
        1_797_325_200,
    )
    .expect("valid")
}

/// The device of [`SIGNER`] that holds the certificate alone, held valid
/// at [`TIMESTAMP`].
fn certified() -> Device {
    Device::certified(
        inka_core::identity::certificate_of(&certificate(), Issuers::shipped())
            .expect("the certificate holds"),
        Issuers::shipped(),
        // 2026-12-15T09:00:00Z.
        1_797_325_200,
    )
    .expect("valid")
}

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

fn decide(files: &Files, request: &str, out: &Path, device: Option<&Device>) {
    let approver = if device.is_some() { SIGNER } else { REVIEWER };
    let decided = files::decide(
        files,
        approver,
        serde_json::from_str(request).expect("a request"),
        TIMESTAMP.parse().expect("a timestamp"),
        Issuers::shipped(),
        device,
    )
    .expect("paths inside the project");
    write(&out.join("request.json"), request.as_bytes());
    let response = serde_json::to_string(&decided.response).expect("a response serializes");
    write(&out.join("response.json"), response.as_bytes());
    for (path, content) in &decided.writes {
        write(&out.join("writes").join(path), content);
    }
}

fn start(files: &Files, out: &Path, device: Option<&Device>) {
    let approver = if device.is_some() { SIGNER } else { REVIEWER };
    let started = files::start(
        files,
        approver,
        &TIMESTAMP.parse().expect("a timestamp"),
        Issuers::shipped(),
        device,
    )
    .expect("paths inside the project");
    let said = json!({"holds": started.holds, "failed": started.failed, "more": started.more});
    write(&out.join("started.json"), said.to_string().as_bytes());
    for (path, content) in &started.writes {
        write(&out.join("writes").join(path), content);
    }
}

/// Writes [`NEW_DEFEATER`] under `out`, and returns its path from the root
/// of the repository, or its absolute path when `out` is outside the
/// repository: where the output goes is the caller's choice.
fn new_defeater(out: &Path) -> String {
    let dir = out.join("files").join(NEW_DEFEATER);
    let mut files = files_of(&repository().join("web/e2e/fixtures/holds"));
    let argument = files
        .get_mut("argument/review.inka")
        .expect("the argument of holds");
    let text = String::from_utf8(argument.clone()).expect("UTF-8");
    let more = text.replace("defeaters: doubt\n", "defeaters: doubt, worry\n")
        + "\nfiat worry {\n    ```\n    The ground may not last.\n    ```\n}\n";
    assert_ne!(more, text, "the root of holds has one defeater");
    *argument = more.into_bytes();
    for (path, content) in &files {
        write(&dir.join(path), content);
    }
    let repository = fs::canonicalize(repository()).expect("the repository");
    let dir = fs::canonicalize(&dir).expect("written");
    match dir.strip_prefix(&repository) {
        Ok(relative) => relative
            .components()
            .map(|part| part.as_os_str().to_str().expect("a UTF-8 name"))
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => dir.to_str().expect("a UTF-8 path").to_owned(),
    }
}

/// Writes [`ITEMS`] under `out`, and returns its path as [`new_defeater`]
/// does.
fn items(out: &Path) -> String {
    let dir = out.join("files").join(ITEMS);
    for (path, content) in [
        (
            "inka.toml",
            "[project]\nname = \"items\"\n\n[values]\nfiles = []\n",
        ),
        ("argument/main.inka", ITEMS_ARGUMENT),
        ("argument/aocs/figures.inka", ITEMS_FIGURE),
        ("figures/layout.svg", ITEMS_IMAGE),
    ] {
        write(&dir.join(path), content.as_bytes());
    }
    let repository = fs::canonicalize(repository()).expect("the repository");
    let dir = fs::canonicalize(&dir).expect("written");
    match dir.strip_prefix(&repository) {
        Ok(relative) => relative
            .components()
            .map(|part| part.as_os_str().to_str().expect("a UTF-8 name"))
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => dir.to_str().expect("a UTF-8 path").to_owned(),
    }
}

/// Writes the certificates under which a drafted record must not be
/// completed: one by a key of no issuer, and one by the test issuer key that
/// expired an hour before the decisions (2026-12-15T08:00:00Z).
fn refused_certificates(out: &Path) {
    write(
        &out.join("files").join("certificate-untrusted"),
        certificate_by(&test_issuer::device_key(99), 0, u64::MAX).as_bytes(),
    );
    write(
        &out.join("files").join("certificate-expired"),
        certificate_by(&test_issuer::current(), 0, 1_797_321_600).as_bytes(),
    );
}

/// Writes the records of `<out>/files/records/`: a record on a node as
/// the session that holds the certificate alone drafts it and as the
/// session that holds the key signs it, and the draft of a record on a part.
fn signed_records(out: &Path) {
    use inka_core::record::node::{Frontend, Label, NodeFields};
    use inka_core::record::part::{Part, PartFields};

    let view_hash = "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29"
        .parse()
        .expect("a hash");
    let on_a_node = || NodeFields {
        target: "fiat:leaf".parse().expect("a target"),
        view_hash,
        side: inka_core::graph::Side::Pro,
        label: Label::Accept,
        comment: Some("as the page showed it".to_owned()),
        re: None,
        ancestors: Vec::new(),
        tags: vec!["power".to_owned()],
        reviewer: SIGNER.to_owned(),
        timestamp: TIMESTAMP.parse().expect("a timestamp"),
        phase: Some("pdr".to_owned()),
        until: None,
        policy_hash: Some(view_hash.to_string()),
        frontend: Frontend::Serve,
        signature: None,
    };
    let on_a_part = PartFields {
        part: Part::List,
        view_hash,
        label: Label::Accept,
        comment: None,
        re: None,
        reviewer: SIGNER.to_owned(),
        timestamp: TIMESTAMP.parse().expect("a timestamp"),
        phase: Some("pdr".to_owned()),
        until: None,
        policy_hash: None,
        frontend: Frontend::Serve,
        signature: None,
    };
    let dir = out.join("files").join("records");
    let draft = certified().sign(on_a_node()).expect("a draft");
    let signed = keyed().sign(on_a_node()).expect("a signed record");
    let part_draft = certified().sign(on_a_part).expect("a draft");
    write(&dir.join("draft"), line(&draft).as_bytes());
    write(&dir.join("signed"), line(&signed).as_bytes());
    write(&dir.join("part-draft"), line(&part_draft).as_bytes());
}

/// Writes `<out>/files/part/`: an accept of the part `list` of the policy
/// of [`WITH_A_POLICY`], as the session that holds the certificate alone
/// drafts it and as the session that holds the key signs it.
fn part_decision(out: &Path) {
    let dir = out.join("files").join("part");
    let files = files_of(&repository().join(WITH_A_POLICY));
    write(&dir.join("fixture"), WITH_A_POLICY.as_bytes());
    write(&dir.join("certificate"), certificate().as_bytes());
    let page = files::policy_page(&files, None, Issuers::shipped(), None)
        .expect("paths inside the project");
    let page = serde_json::to_value(&page).expect("a page serializes");
    let request = json!({
        "version": page["proposal"]["version"],
        "replaced": {"kind": "no_version"},
        "decision": {"label": "accept", "part": "list", "comment": null},
    })
    .to_string();
    write(&dir.join("request.json"), request.as_bytes());
    for (case, device) in [("drafted", certified()), ("keyed", keyed())] {
        let decided = files::decide_on_part_in(
            &files,
            SIGNER,
            serde_json::from_str(&request).expect("a request"),
            TIMESTAMP.parse().expect("a timestamp"),
            Issuers::shipped(),
            Some(&device),
            inka_core::record::node::Frontend::Serve,
        )
        .expect("paths inside the project");
        let response = serde_json::to_string(&decided.response).expect("a response serializes");
        write(&dir.join(case).join("response.json"), response.as_bytes());
        for (path, content) in &decided.writes {
            write(&dir.join(case).join("writes").join(path), content);
        }
    }
}

/// A record as the one JSON line the store holds.
fn line(record: &impl serde::Serialize) -> String {
    serde_json::to_string(record).expect("a record serializes")
}

/// Writes the preview of the fixture `name` and the image files its
/// figures name, under `dir`.
fn previews(files: &Files, name: &str, dir: &Path) {
    // The project with items previews a text that refers to them, as
    // a block of the namespace `aocs` reads it.
    let (previewed, namespace) = if name == ITEMS {
        (ITEMS_PREVIEW, Some("aocs".to_owned()))
    } else {
        (PREVIEW, None)
    };
    let preview = files::preview(
        files,
        &inka_core::wire::PreviewRequest {
            text: previewed.to_owned(),
            namespace: namespace.clone(),
        },
    )
    .expect("paths inside the project");
    write(
        &dir.join("preview.json"),
        serde_json::to_string(&preview)
            .expect("a preview serializes")
            .as_bytes(),
    );
    write(&dir.join("preview.txt"), previewed.as_bytes());
    write(
        &dir.join("preview-namespace"),
        namespace.unwrap_or_default().as_bytes(),
    );
    write(
        &dir.join("figure-files.json"),
        serde_json::to_string(&files::figure_files(files))
            .expect("a list serializes")
            .as_bytes(),
    );
}

/// The decisions of a fixture: the acceptance `request` of the page `page`
/// as an unsigned session, a signed one and one whose key is held outside
/// the core make it, with the reviewer's `until` on it, and on a view that
/// is no longer the one shown.
fn decisions(files: &Files, dir: &Path, page: &Value, certified: &Device, request: Value) {
    decide(
        files,
        &request.to_string(),
        &dir.join("decide-accepted"),
        None,
    );
    decide(
        files,
        &request.to_string(),
        &dir.join("decide-signed"),
        Some(certified),
    );
    decide(
        files,
        &request.to_string(),
        &dir.join("decide-keyed"),
        Some(&keyed()),
    );
    // The same decision with the reviewer's `until` on it: the
    // first phase a record may name, which is recorded, or, in a
    // project without phases, a phase it does not have, which is
    // refused.
    let mut reserved = request.clone();
    reserved["decision"]["until"] = page["deadlines"]["ahead"]
        .get(0)
        .cloned()
        .unwrap_or_else(|| json!("M1"));
    decide(
        files,
        &reserved.to_string(),
        &dir.join("decide-until"),
        None,
    );
    let mut outdated = request;
    outdated["view_hash"] = json!(format!("sha256:{}", "0".repeat(64)));
    decide(
        files,
        &outdated.to_string(),
        &dir.join("decide-outdated"),
        None,
    );
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).expect("the directory to write to"));
    let made = [new_defeater(&out), items(&out)];
    refused_certificates(&out);
    signed_records(&out);
    part_decision(&out);
    let fixtures = FIXTURES
        .iter()
        .map(|fixture| (*fixture).to_owned())
        .chain(made);
    for fixture in fixtures {
        let files = files_of(&repository().join(&fixture));
        let name = Path::new(&fixture)
            .file_name()
            .expect("a name")
            .to_str()
            .expect("UTF-8");
        let dir = out.join(name);
        write(&dir.join("fixture"), fixture.as_bytes());
        let certified = certified();
        let chosen = QueueChoice::new(
            vec![StateFilter::NotAccepted, StateFilter::OnHold],
            &[],
            &[],
            QueueOrder::ById,
        );
        let default = QueueChoice::default();
        for (reviewer, choice, file) in [
            (None, &default, "page--.json"),
            (
                Some(Reviewing::unsigned(REVIEWER)),
                &default,
                "page-e2e.json",
            ),
            (
                Some(Reviewing::signed(certified.signer())),
                &default,
                "page-iwata-signed.json",
            ),
            (
                Some(Reviewing::unsigned(REVIEWER)),
                &chosen,
                "page-chosen.json",
            ),
        ] {
            let page = files::page(&files, reviewer, Issuers::shipped(), choice)
                .expect("paths inside the project");
            let text = serde_json::to_string(&page).expect("a page serializes");
            write(&dir.join(file), text.as_bytes());
        }
        write(&dir.join("certificate"), certificate().as_bytes());
        write(&dir.join("choice.json"), CHOICE.as_bytes());
        previews(&files, name, &dir);
        let page: Value = serde_json::from_slice(
            &fs::read(dir.join("page-e2e.json")).expect("the page was written"),
        )
        .expect("JSON");
        start(&files, &dir.join("start-e2e"), None);
        start(&files, &dir.join("start-signed"), Some(&certified));
        if let Some(request) = acceptance_of(&page) {
            decisions(&files, &dir, &page, &certified, request);
        }
    }
}

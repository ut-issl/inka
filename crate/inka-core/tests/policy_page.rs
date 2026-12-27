//! The review of the parts of a policy as a page is handed it
//! (`docs/en/design/web-ui.md` → The policy page): what `inka review
//! --policy` shows, computed from the files of the project, and a decision
//! on a part that writes what `inka review --policy` writes.

use std::fs;
use std::path::Path;

use inka_core::counting::Reviewing;
use inka_core::files::{self, Files};
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{Device, Issuers, Provider};
use inka_core::policy::review::Choice;
use inka_core::queue::QueueChoice;
use inka_core::record::Recorded;
use inka_core::record::Timestamp;
use inka_core::record::node::{Frontend, Label};
use inka_core::recording::{PartOperation, Replaced};
use inka_core::wire::{
    DecisionResponse, Page, PartDecisionData, PartDecisionRequest, PolicyData, PolicyPage,
};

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
    the cell is charged

    and stays so
    ```
}
";

/// `carol` is the chief, who accepts every part of the policy, and `alice`
/// the lead, who accepts the fiats.
const FIRST: &str = "\
role chief { carol }
role lead { alice }

accept policy {
    require: role(chief)
}

accept fiat * {
    require: role(lead)
}
";

const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
                        [policy]\nfile = \"project.inkapolicy\"\n";

/// A project with `ARGUMENT` and the policy `policy`, which no
/// one has accepted.
fn project(policy: &str) -> Project {
    let project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(project.dir.path().join("inka.toml"), MANIFEST).expect("the manifest writes");
    write(&project, policy);
    project
}

/// A project whose policy `FIRST` is formal as a first version.
fn founded() -> Project {
    let mut project = project(FIRST);
    project.found_policy("founder");
    project
}

fn write(project: &Project, policy: &str) {
    fs::write(project.dir.path().join("project.inkapolicy"), policy).expect("the policy writes");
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

/// The policy page of `project` for `reviewer`, unsigned, against
/// `replaced`.
fn page(project: &Project, reviewer: Option<&str>, replaced: Option<&Choice>) -> PolicyPage {
    files::policy_page(
        &files_of(project.dir.path()),
        reviewer.map(Reviewing::unsigned),
        Issuers::shipped(),
        replaced,
    )
    .expect("the files are inside the project")
}

fn data(page: PolicyPage) -> PolicyData {
    match page {
        PolicyPage::Policy(data) => data,
        PolicyPage::Unavailable { message } => panic!("a policy to review: {message}"),
    }
}

fn instant() -> Timestamp {
    "2026-12-15T09:00:00Z".parse().expect("an instant")
}

fn later() -> Timestamp {
    "2026-12-15T09:01:00Z".parse().expect("an instant")
}

/// The decision `decision` of `reviewer`, unsigned, on the files of
/// `project`, with the version in the file as the one on screen.
fn decide(
    project: &Project,
    reviewer: &str,
    replaced: Choice,
    decision: PartDecisionData,
) -> files::Decided {
    decide_at(project, reviewer, replaced, decision, instant())
}

fn decide_at(
    project: &Project,
    reviewer: &str,
    replaced: Choice,
    decision: PartDecisionData,
    timestamp: Timestamp,
) -> files::Decided {
    files::decide_on_part_in(
        &files_of(project.dir.path()),
        reviewer,
        PartDecisionRequest {
            version: project.policy_version().to_string(),
            replaced,
            decision,
        },
        timestamp,
        Issuers::shipped(),
        None,
        Frontend::Serve,
    )
    .expect("the files are inside the project")
}

fn accept(part: &str) -> PartDecisionData {
    PartDecisionData::Accept {
        part: part.to_owned(),
        comment: None,
    }
}

/// Writes what a decision wrote into the project, as a server does.
fn write_back(project: &Project, writes: &Files) {
    for (path, content) in writes {
        let target = project.dir.path().join(path);
        fs::create_dir_all(target.parent().expect("a parent")).expect("the parent is made");
        fs::write(target, content).expect("the file is written");
    }
}

#[test]
fn the_page_of_a_first_version_puts_no_version_forward_and_lists_every_part() {
    // Arrange
    let project = project(FIRST);

    // Act
    let shown = data(page(&project, Some("carol"), None));

    // Assert: reviewed against what the store puts forward.
    assert_eq!(shown.proposal.proposed, Some(Choice::NoVersion));
    assert!(!shown.proposal.any_formal);
    let review = shown.review.expect("a review against no version");
    assert_eq!(review.replaced, Some(Choice::NoVersion));
    let names: Vec<&str> = review.parts.iter().map(|part| part.part.as_str()).collect();
    assert_eq!(
        names,
        [
            "role:chief",
            "role:lead",
            "rule:accept fiat *",
            "rule:accept policy",
            "list"
        ]
    );
    assert_eq!(shown.refused, None);
    assert_eq!(shown.records_nothing, None);
    // Both roles name their member by name: the conversion to accounts has
    // something to convert in each.
    assert_eq!(shown.named_roles, ["chief", "lead"]);
}

#[test]
fn the_page_lists_only_the_changed_part_with_the_node_whose_requirement_changes() {
    // Arrange: a formal version, and an edit of the body of one rule.
    let project = founded();
    let base = project.policy_version().to_string();
    write(&project, &FIRST.replace("role(lead)", "any(2)"));

    // Act
    let shown = data(page(&project, None, None));

    // Assert: the one formal version is put forward, and reviewed against.
    assert_eq!(shown.proposal.proposed, Some(Choice::Version(base.clone())));
    let review = shown.review.expect("a review against the version proposed");
    assert_eq!(review.replaced, Some(Choice::Version(base)));
    assert_eq!(review.parts.len(), 1);
    let part = &review.parts[0];
    assert_eq!(part.part, "rule:accept fiat *");
    let effect = &part.effects[0];
    assert_eq!(effect.selects, ["cell"]);
    let node = &effect.changed[0];
    assert_eq!(
        (node.id.as_str(), node.opening.as_str()),
        ("cell", "the cell is charged")
    );
    assert_eq!(node.before[0].require.as_deref(), Some("role(lead, 1)"));
    assert_eq!(node.after[0].require.as_deref(), Some("any(2)"));
    // As JSON, the shape the page reads.
    let json = serde_json::to_value(PolicyPage::Policy(PolicyData {
        proposal: shown.proposal,
        review: Some(review),
        refused: None,
        records_nothing: None,
        named_roles: shown.named_roles,
    }))
    .expect("JSON");
    assert_eq!(json["kind"], "policy");
    assert_eq!(json["proposal"]["proposed"]["kind"], "version");
    assert_eq!(json["named_roles"], serde_json::json!(["chief", "lead"]));
    assert_eq!(
        json["review"]["parts"][0]["effects"][0]["changed"][0]["after"][0],
        serde_json::json!({"rule": "accept fiat *", "require": "any(2)"})
    );
}

#[test]
fn a_version_stated_that_is_not_formal_is_refused_and_nothing_is_reviewed_against_it() {
    // Arrange
    let project = founded();
    write(&project, &FIRST.replace("role(lead)", "any(2)"));
    let unknown = format!("sha256:{}", "0".repeat(64));

    // Act
    let shown = data(page(
        &project,
        Some("carol"),
        Some(&Choice::Version(unknown.clone())),
    ));

    // Assert
    assert_eq!(shown.review, None);
    assert_eq!(
        shown.refused,
        Some(format!(
            "the policy in the file cannot replace {unknown}: it is not a formal version of the \
             policy"
        ))
    );
}

#[test]
fn with_two_versions_in_force_and_none_named_the_reviewer_chooses_first() {
    // Arrange: two branches each replace the formal version, and are merged;
    // the file is then edited again.
    let mut main = founded();
    let base = main.policy_version();
    let mut branch = main.fork();
    write(&main, &FIRST.replace("{ alice }", "{ alice, bob }"));
    main.adopt_policy("carol", base);
    write(&branch, &FIRST.replace("{ alice }", "{ alice, dave }"));
    branch.adopt_policy("carol", base);
    main.merge(&branch);
    write(&main, &FIRST.replace("{ alice }", "{ alice, erin }"));

    // Act
    let shown = data(page(&main, Some("carol"), None));

    // Assert: nothing is put forward, and nothing is reviewed until a
    // version is stated.
    assert_eq!(shown.proposal.candidates.len(), 2);
    assert_eq!(shown.proposal.proposed, None);
    assert_eq!(shown.review, None);
    assert_eq!(shown.refused, None);
    let stated = Choice::Version(shown.proposal.candidates[0].clone());
    let chosen = data(page(&main, Some("carol"), Some(&stated)));
    assert_eq!(
        chosen.review.expect("a review").replaced,
        Some(stated.clone())
    );
}

#[test]
fn a_formal_version_lists_no_part_and_the_holds_in_force() {
    // Arrange: a hold on a part of a formal version.
    let mut project = founded();
    let version = project.policy_version();
    project
        .apply_on_part(
            "erin",
            PartOperation::Hold {
                part: "list".to_owned(),
                comment: Some("a rule is missing".to_owned()),
            },
            Replaced::Version(version),
        )
        .expect("the hold is recorded");

    // Act: whatever is stated, nothing is replaced.
    let stated = Choice::Version(format!("sha256:{}", "0".repeat(64)));
    let shown = data(page(&project, None, Some(&stated)));

    // Assert
    assert!(shown.proposal.formal);
    let review = shown.review.expect("the review of a formal version");
    assert!(review.formal);
    assert_eq!(review.parts, Vec::new());
    assert_eq!(review.holds.len(), 1);
    assert_eq!(review.holds[0].part, "list");
    assert_eq!(shown.refused, None);
}

#[test]
fn a_project_without_a_policy_has_no_policy_page_and_its_page_names_no_version() {
    // Arrange: a project without a policy.
    let project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");

    // Act
    let shown = page(&project, None, None);
    let argument = files::page(
        &files_of(project.dir.path()),
        None,
        Issuers::shipped(),
        &QueueChoice::default(),
    )
    .expect("the files are inside the project");

    // Assert
    assert_eq!(
        shown,
        PolicyPage::Unavailable {
            message: "the project has no policy: there is no part of a policy to record on"
                .to_owned()
        }
    );
    let Page::Argument(snapshot) = argument else {
        panic!("the project presents");
    };
    assert_eq!(snapshot.policy_version, None);
    let json = serde_json::to_value(&snapshot).expect("JSON");
    assert!(json.get("policy_version").is_none(), "left out of the JSON");
}

#[test]
fn the_page_of_the_argument_names_the_version_of_the_policy_in_the_file() {
    // Arrange
    let project = project(FIRST);

    // Act
    let argument = files::page(
        &files_of(project.dir.path()),
        None,
        Issuers::shipped(),
        &QueueChoice::default(),
    )
    .expect("the files are inside the project");

    // Assert
    let Page::Argument(snapshot) = argument else {
        panic!("the project presents");
    };
    assert_eq!(
        snapshot.policy_version,
        Some(project.policy_version().to_string())
    );
}

#[test]
fn an_accept_writes_the_record_and_the_version_that_inka_review_policy_writes() {
    // Arrange: the same project twice.
    let on_the_page = project(FIRST);
    let mut on_the_terminal = on_the_page.fork();
    let version = on_the_page.policy_version();

    // Act: decided from the files, and recorded on the disk.
    let decided = decide(&on_the_page, "carol", Choice::NoVersion, accept("list"));
    let native = on_the_terminal.accept_part("carol", "list", Replaced::None);

    // Assert: one record appended to the reviewer's file, and the version
    // stored under its hash, as the terminal stores it.
    let DecisionResponse::Recorded { records, defeaters } = &decided.response else {
        panic!("recorded: {:?}", decided.response);
    };
    assert_eq!(defeaters, &None);
    let hex = version.to_string().replace("sha256:", "");
    let stored = format!("records/policies/{hex}.inkapolicy");
    assert_eq!(
        decided.writes.keys().collect::<Vec<_>>(),
        ["records/carol.jsonl", &stored]
    );
    assert_eq!(
        decided.writes[&stored],
        fs::read(on_the_terminal.dir.path().join(&stored)).expect("the version is stored")
    );
    let line = String::from_utf8(decided.writes["records/carol.jsonl"].clone()).expect("text");
    let Recorded::Part(record) = Recorded::from_line(line.trim_end()).expect("a record") else {
        panic!("a record on a part");
    };
    assert_eq!(records, &[record.id().to_string()]);
    // The same fields as the terminal's record, but for the instant and the
    // front end, which is there to tell them apart.
    assert_eq!(record.frontend(), Frontend::Serve);
    assert_eq!(record.label(), Label::Accept);
    assert_eq!(record.part(), native.part());
    assert_eq!(record.view_hash(), native.view_hash());
    assert_eq!(record.policy_hash(), native.policy_hash());
    assert_eq!(record.reviewer(), native.reviewer());
    assert_eq!(record.signature(), None);
}

#[test]
fn every_label_is_recorded_and_the_page_then_shows_it() {
    // Arrange: a change of one rule of a formal version.
    let project = founded();
    let base = Choice::Version(project.policy_version().to_string());
    write(&project, &FIRST.replace("role(lead)", "any(2)"));
    let part = "rule:accept fiat *";
    let record = |decision| {
        let decided = decide(&project, "erin", base.clone(), decision);
        assert!(
            matches!(decided.response, DecisionResponse::Recorded { .. }),
            "{:?}",
            decided.response
        );
        write_back(&project, &decided.writes);
    };

    // Act: a hold, an abstain on it by another, and its release.
    record(PartDecisionData::Hold {
        part: part.to_owned(),
        comment: "why two?".to_owned(),
    });
    let with_hold = data(page(&project, Some("erin"), Some(&base)))
        .review
        .expect("a review");
    let hold = with_hold.holds[0].id.clone();
    let abstained = decide(
        &project,
        "carol",
        base.clone(),
        PartDecisionData::Abstain {
            part: None,
            hold: Some(hold.clone()),
            comment: None,
        },
    );
    write_back(&project, &abstained.writes);
    let for_carol = data(page(&project, Some("carol"), Some(&base)))
        .review
        .expect("a review");
    record(PartDecisionData::Release {
        hold: hold.clone(),
        comment: "answered".to_owned(),
    });
    let released = data(page(&project, Some("erin"), Some(&base)))
        .review
        .expect("a review");

    // Assert
    assert_eq!(with_hold.parts[0].own, Some(Label::Hold));
    assert_eq!(with_hold.holds[0].part, part);
    assert!(matches!(
        abstained.response,
        DecisionResponse::Recorded { .. }
    ));
    assert_eq!(for_carol.abstained, [hold]);
    assert_eq!(released.holds, Vec::new());
}

#[test]
fn what_the_rules_refuse_is_refused_in_their_words_and_writes_nothing() {
    // Arrange
    let project = project(FIRST);
    let first = decide(&project, "carol", Choice::NoVersion, accept("list"));
    write_back(&project, &first.writes);

    // Act
    let again = decide_at(
        &project,
        "carol",
        Choice::NoVersion,
        accept("list"),
        later(),
    );
    let with_a_reason = decide_at(
        &project,
        "carol",
        Choice::NoVersion,
        PartDecisionData::Accept {
            part: "list".to_owned(),
            comment: Some("read again".to_owned()),
        },
        later(),
    );
    let blank = decide(
        &project,
        "carol",
        Choice::NoVersion,
        PartDecisionData::Hold {
            part: "role:lead".to_owned(),
            comment: "  ".to_owned(),
        },
    );
    let unknown = decide(&project, "carol", Choice::NoVersion, accept("role:nobody"));
    let neither = decide(
        &project,
        "carol",
        Choice::NoVersion,
        PartDecisionData::Abstain {
            part: None,
            hold: None,
            comment: None,
        },
    );
    let not_formal = Choice::Version(format!("sha256:{}", "0".repeat(64)));
    let replacing = decide(&project, "carol", not_formal, accept("role:lead"));

    // Assert: a further record must say why, and the page may ask for it.
    let DecisionResponse::Refused {
        comment_required, ..
    } = &again.response
    else {
        panic!("refused: {:?}", again.response);
    };
    assert_eq!(comment_required, &Some(true));
    assert!(
        matches!(with_a_reason.response, DecisionResponse::Recorded { .. }),
        "{:?}",
        with_a_reason.response
    );
    let message = |decided: &files::Decided| match &decided.response {
        DecisionResponse::Refused {
            message,
            comment_required: None,
        } => message.clone(),
        other => panic!("refused: {other:?}"),
    };
    assert!(message(&blank).contains("comment"), "{}", message(&blank));
    assert_eq!(message(&unknown), "the policy has no part `role:nobody`");
    assert_eq!(
        message(&neither),
        "an abstain names the part it is on, or the hold it is about, and not both"
    );
    assert!(
        message(&replacing).contains("it is not a formal version of the policy"),
        "{}",
        message(&replacing)
    );
    for decided in [&again, &blank, &unknown, &neither, &replacing] {
        assert_eq!(decided.writes, Files::new());
    }
}

#[test]
fn a_policy_that_is_no_longer_the_version_on_screen_is_a_change() {
    // Arrange: the page showed a version, and the file was edited since.
    let project = project(FIRST);
    let shown = project.policy_version().to_string();
    write(&project, &FIRST.replace("role(lead)", "any(2)"));

    // Act
    let decided = files::decide_on_part_in(
        &files_of(project.dir.path()),
        "carol",
        PartDecisionRequest {
            version: shown,
            replaced: Choice::NoVersion,
            decision: accept("list"),
        },
        instant(),
        Issuers::shipped(),
        None,
        Frontend::Serve,
    )
    .expect("the files are inside the project");

    // Assert
    assert_eq!(decided.response, DecisionResponse::Changed);
    assert_eq!(decided.writes, Files::new());
}

/// `iwata` is the chief, whose acceptance of a part counts only signed.
const SIGNED_ONLY: &str = "\
role chief { iwata }

accept policy {
    require: role(chief)
    only: signed
}
";

/// [`SIGNED_ONLY`] with a role added: a change of the parts `role:lead` and
/// `list`, which is judged under the rule of the version it replaces.
const SIGNED_ONLY_CHANGED: &str = "\
role chief { iwata }
role lead { alice }

accept policy {
    require: role(chief)
    only: signed
}
";

/// A project whose policy [`SIGNED_ONLY`] is formal as a first version, and
/// whose file holds [`SIGNED_ONLY_CHANGED`]; with the version it replaces.
fn changed_under_signed_only() -> (Project, Choice) {
    let mut project = project(SIGNED_ONLY);
    project.found_policy("founder");
    let base = Choice::Version(project.policy_version().to_string());
    write(&project, SIGNED_ONLY_CHANGED);
    (project, base)
}

/// The device of `iwata` with its key, and the same device holding its
/// certificate alone, as the core of a page holds it for a session that
/// signs.
fn iwata_s_devices() -> (Device, Device) {
    let key = test_issuer::device_key(4);
    let certificate = Grant {
        reviewer: "iwata",
        provider: Provider::GitHub,
        account: "1001",
        display_name: "Iwata",
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::current());
    let certified = Device::certified(certificate.clone(), Issuers::shipped(), 0)
        .expect("the certificate holds");
    let device = Device::new(key, certificate, Issuers::shipped(), 0).expect("the device signs");
    (device, certified)
}

/// The decision `decision` of `iwata` under `device`, on the files of
/// `project`, with the version in the file as the one on screen.
fn decide_under(
    project: &Project,
    device: &Device,
    replaced: Choice,
    decision: PartDecisionData,
) -> files::Decided {
    files::decide_on_part_in(
        &files_of(project.dir.path()),
        "iwata",
        PartDecisionRequest {
            version: project.policy_version().to_string(),
            replaced,
            decision,
        },
        instant(),
        Issuers::shipped(),
        Some(device),
        Frontend::Serve,
    )
    .expect("the files are inside the project")
}

/// The record on a part the last line of `content` holds.
fn last_part_record(content: &[u8]) -> inka_core::record::part::PartRecord {
    let text = std::str::from_utf8(content).expect("text");
    match Recorded::from_line(text.lines().last().expect("a line")).expect("a record") {
        Recorded::Part(record) => record,
        Recorded::Node(_) => panic!("a record on a part"),
    }
}

/// Writes what a decision under a certificate alone wrote into the
/// project, as a page and its server do: the draft signed by the key of
/// `device`, in place of the draft, and the version beside it. Returns the
/// draft and the signed record.
fn sign_and_write_back(
    project: &Project,
    writes: &Files,
    device: &Device,
) -> (
    inka_core::record::part::PartRecord,
    inka_core::record::part::PartRecord,
) {
    let name = "records/iwata.jsonl";
    let draft = last_part_record(&writes[name]);
    let signed = device
        .sign(draft.fields())
        .expect("the key signs")
        .verified(Issuers::shipped())
        .expect("the signed record verifies");
    let before = fs::read_to_string(project.dir.path().join(name)).unwrap_or_default();
    let mut files = writes.clone();
    files.insert(
        name.to_owned(),
        format!(
            "{before}{}\n",
            serde_json::to_string(&signed).expect("a record serializes")
        )
        .into_bytes(),
    );
    write_back(project, &files);
    (draft, signed)
}

#[test]
fn a_session_under_a_certificate_alone_drafts_the_record_the_key_of_the_device_writes() {
    // Arrange: the device of `iwata`, and the same certificate without its
    // key, which is what the core of a page holds.
    let project = project(SIGNED_ONLY);
    let (device, certified) = iwata_s_devices();
    assert!(!certified.signs());
    let version = project.policy_version();
    let stored = format!(
        "records/policies/{}.inkapolicy",
        version.to_string().trim_start_matches("sha256:")
    );

    // Act: the same accept under the certificate alone, and under the key.
    let drafted = decide_under(&project, &certified, Choice::NoVersion, accept("list"));
    let keyed = decide_under(&project, &device, Choice::NoVersion, accept("list"));

    // Assert: the answer names the record the key writes, and the files
    // written are the reviewer's file and the version of the policy.
    assert!(
        matches!(drafted.response, DecisionResponse::Recorded { .. }),
        "{:?}",
        drafted.response
    );
    assert_eq!(drafted.response, keyed.response);
    assert_eq!(
        drafted.writes.keys().collect::<Vec<_>>(),
        ["records/iwata.jsonl", stored.as_str()]
    );
    assert_eq!(drafted.writes[&stored], keyed.writes[&stored]);
    // The draft is addressed to the key, with the placeholder for `sig`.
    let draft = last_part_record(&drafted.writes["records/iwata.jsonl"]);
    let signature = draft.signature().expect("addressed to the key");
    assert_eq!(signature.key_id, device.key_id());
    assert_eq!(
        signature.cert,
        device.certificate_line().expect("a certificate line")
    );
    assert_eq!(signature.sig, inka_core::identity::UNSIGNED_SIG);
    // It does not verify, so a store holding it would not load.
    assert!(draft.clone().verified(Issuers::shipped()).is_err());
    // Once the key fills the signature in, it is the record the device
    // writes, byte for byte, under the identifier the draft had.
    let signed = device.sign(draft.fields()).expect("the key signs");
    assert_eq!(signed.id(), draft.id());
    assert_eq!(
        format!(
            "{}\n",
            serde_json::to_string(&signed).expect("a record serializes")
        )
        .into_bytes(),
        keyed.writes["records/iwata.jsonl"]
    );
}

#[test]
fn every_label_drafted_under_a_certificate_alone_counts_once_the_key_has_signed_it() {
    // Arrange: a change of a policy whose parts are accepted by signed
    // records only.
    let (project, base) = changed_under_signed_only();
    let (device, certified) = iwata_s_devices();
    let reviewing = || Some(Reviewing::signed(certified.signer()));
    let shown = || {
        data(
            files::policy_page(
                &files_of(project.dir.path()),
                reviewing(),
                Issuers::shipped(),
                Some(&base),
            )
            .expect("the files are inside the project"),
        )
    };
    let record = |decision| {
        let decided = decide_under(&project, &certified, base.clone(), decision);
        assert!(
            matches!(decided.response, DecisionResponse::Recorded { .. }),
            "{:?}",
            decided.response
        );
        let (draft, signed) = sign_and_write_back(&project, &decided.writes, &device);
        assert_eq!(signed.id(), draft.id());
        signed
    };
    let said = |comment: &str| Some(comment.to_owned());

    // Act: a hold, an abstain on it, its release, an abstain on a part, and
    // then an accept of every part, each drafted, signed and written.
    assert_eq!(shown().records_nothing, None);
    let hold = record(PartDecisionData::Hold {
        part: "list".to_owned(),
        comment: "is this every rule?".to_owned(),
    });
    let with_hold = shown().review.expect("a review");
    record(PartDecisionData::Abstain {
        part: None,
        hold: Some(hold.id().to_string()),
        comment: said("not mine to release"),
    });
    let abstained = shown().review.expect("a review");
    record(PartDecisionData::Release {
        hold: hold.id().to_string(),
        comment: "it is".to_owned(),
    });
    let released = shown().review.expect("a review");
    record(PartDecisionData::Abstain {
        part: Some("role:lead".to_owned()),
        hold: None,
        comment: None,
    });
    let own_abstain = shown().review.expect("a review");
    for part in ["role:lead", "list"] {
        record(PartDecisionData::Accept {
            part: part.to_owned(),
            comment: said("read"),
        });
    }
    let accepted = shown();
    // A further record on a part the signed records of the session are on
    // must say why, as under the key: they are the session's own.
    let again = decide_under(&project, &certified, base.clone(), accept("list"));

    // Assert: each record is the session's own once signed, the hold was in
    // force and is released, and the acceptances make the version formal
    // under a rule that keeps signed records only.
    assert_eq!(with_hold.holds.len(), 1);
    assert_eq!(with_hold.holds[0].id, hold.id().to_string());
    assert_eq!(abstained.abstained, [hold.id().to_string()]);
    assert_eq!(released.holds, Vec::new());
    let own = |review: &inka_core::policy::review::PolicyReview, name: &str| {
        (review.parts.iter())
            .find(|part| part.part == name)
            .and_then(|part| part.own)
    };
    assert_eq!(own(&own_abstain, "role:lead"), Some(Label::Abstain));
    assert!(!own_abstain.formal);
    assert!(accepted.proposal.formal, "{:?}", accepted.review);
    assert!(
        matches!(
            again.response,
            DecisionResponse::Refused {
                comment_required: Some(true),
                ..
            }
        ),
        "{:?}",
        again.response
    );
    assert_eq!(again.writes, Files::new());
    // Every line of the store verifies: none is a draft.
    let loaded = inka_core::records::load(&project.store(), Issuers::shipped())
        .expect("the store loads and verifies");
    let of_iwata: Vec<_> = (loaded.on_parts().iter())
        .filter(|record| record.reviewer() == "iwata")
        .collect();
    assert_eq!(of_iwata.len(), 6);
    assert!(of_iwata.iter().all(|record| record.signer().is_some()));
}

#[test]
fn an_unsigned_acceptance_does_not_count_where_the_rule_keeps_signed_records() {
    // Arrange: the same change, accepted by `iwata` without a signature.
    let (project, base) = changed_under_signed_only();

    // Act
    for part in ["role:lead", "list"] {
        let decided = decide(&project, "iwata", base.clone(), accept(part));
        assert!(
            matches!(decided.response, DecisionResponse::Recorded { .. }),
            "{:?}",
            decided.response
        );
        write_back(&project, &decided.writes);
    }
    let shown = data(page(&project, Some("iwata"), Some(&base)));

    // Assert: what makes the signed acceptances count is the signature.
    assert!(!shown.proposal.formal);
}

#[test]
fn an_abstain_on_a_part_names_the_part_and_no_hold_and_the_review_then_shows_it() {
    // Arrange
    let project = project(FIRST);

    // Act: an abstain on the part itself, and the review read again.
    let decided = decide(
        &project,
        "carol",
        Choice::NoVersion,
        PartDecisionData::Abstain {
            part: Some("role:lead".to_owned()),
            hold: None,
            comment: None,
        },
    );
    write_back(&project, &decided.writes);
    let after = data(page(&project, Some("carol"), None))
        .review
        .expect("a review");

    // Assert: the record is on the part, about no hold.
    assert!(
        matches!(decided.response, DecisionResponse::Recorded { .. }),
        "{:?}",
        decided.response
    );
    let line = String::from_utf8(decided.writes["records/carol.jsonl"].clone()).expect("text");
    let Recorded::Part(record) = Recorded::from_line(line.trim_end()).expect("a record") else {
        panic!("a record on a part");
    };
    assert_eq!(record.label(), Label::Abstain);
    assert_eq!(record.part().to_string(), "role:lead");
    assert_eq!(record.re(), None);
    let own: Vec<_> = (after.parts.iter())
        .map(|part| (part.part.as_str(), part.own))
        .collect();
    assert_eq!(own[0], ("role:chief", None));
    assert_eq!(own[1], ("role:lead", Some(Label::Abstain)));
    assert_eq!(after.abstained, Vec::<String>::new());
}

#[test]
fn a_version_stated_that_does_not_read_is_refused_only_while_the_policy_is_not_formal() {
    // Arrange: a formal policy with a hold on a part, and a choice whose
    // version is no hash.
    let mut formal = founded();
    let version = formal.policy_version();
    let hold = formal
        .apply_on_part(
            "erin",
            PartOperation::Hold {
                part: "list".to_owned(),
                comment: Some("a rule is missing".to_owned()),
            },
            Replaced::Version(version),
        )
        .expect("the hold is recorded");
    let not_a_hash = || Choice::Version("not-a-hash".to_owned());
    let proposed = project(FIRST);

    // Act: nothing is replaced once the version is formal, so the choice is
    // not read there; on a version that is not formal it is.
    let released = decide(
        &formal,
        "erin",
        not_a_hash(),
        PartDecisionData::Release {
            hold: hold.id().to_string(),
            comment: "answered".to_owned(),
        },
    );
    let refused = decide(&proposed, "carol", not_a_hash(), accept("list"));

    // Assert: the release names the formal version itself.
    assert!(
        matches!(released.response, DecisionResponse::Recorded { .. }),
        "{:?}",
        released.response
    );
    let line = String::from_utf8(released.writes["records/erin.jsonl"].clone()).expect("text");
    let last = line.lines().last().expect("a line");
    let Recorded::Part(record) = Recorded::from_line(last).expect("a record") else {
        panic!("a record on a part");
    };
    assert_eq!(record.policy_version(), Some(version));
    assert_eq!(
        refused.response,
        DecisionResponse::Refused {
            message: "`not-a-hash` is not the hash of a version".to_owned(),
            comment_required: None
        }
    );
    assert_eq!(refused.writes, Files::new());
}

#[test]
fn an_accept_of_current_under_eval_clean_is_refused_by_the_page_while_the_evaluation_fails() {
    // Arrange: the first version asks `eval-clean` of `current`, and is
    // formal. No node is accepted, and the phase is advanced in the file.
    let asking = "\
role chief { carol }
phases { draft, pdr }
current draft

accept policy current {
    require: eval-clean and role(chief)
}
";
    let mut project = project(asking);
    project.found_policy("founder");
    let first = project.policy_version();
    write(&project, &asking.replace("current draft", "current pdr"));
    let replaced = || Choice::Version(first.to_string());

    // Act: the chief accepts on the page, before and after the argument is
    // accepted.
    let refused = decide(&project, "carol", replaced(), accept("current"));
    project.accept("alice", "cell");
    project.accept("alice", "root");
    let recorded = decide(&project, "carol", replaced(), accept("current"));

    // Assert: the refusal is the sentence of the core, and hands back no
    // file; once the evaluation passes, the record is written.
    assert_eq!(
        refused.response,
        DecisionResponse::Refused {
            message: format!(
                "the acceptance of `current` is not recorded: a rule of the version {first}, \
                 which it replaces, asks for a clean evaluation (`eval-clean`), and the \
                 evaluation under that version does not pass: established 0/2; blame: \
                 fiat:cell: no acceptance covers the current content; objective:root: no \
                 acceptance covers the current content"
            ),
            comment_required: None,
        }
    );
    assert_eq!(refused.writes, Files::new());
    assert!(
        matches!(recorded.response, DecisionResponse::Recorded { .. }),
        "{:?}",
        recorded.response
    );
    assert!(recorded.writes.contains_key("records/carol.jsonl"));
}

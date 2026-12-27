//! Subprocess tests for `inka review --policy`, the review of the parts of
//! a policy (`docs/en/design/cli.md` → Reviewing the policy): the list of
//! the parts that changed, one record on a part given on the command line,
//! and how the version replaced is stated.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use inka_core::recording::Replaced;
use serde_json::Value;

mod common;

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    // No key of the person running the tests signs what they record.
    command.env(
        "INKA_CONFIG_DIR",
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
    );
    command
}

/// `root` rests on `leaf`, a `#power` node.
const ARGUMENT: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
     fiat leaf #power {\n    ```\n    the leaf is given\n    ```\n}\n";

/// `carol` is the chief, who accepts the parts of the policy.
const FIRST: &str = "role chief { carol }\nrole lead { alice }\n\n\
     accept policy {\n    require: role(chief)\n}\n\n\
     accept * #power {\n    require: role(lead)\n}\n";

/// A project with `ARGUMENT` under the policy `FIRST`, formal
/// as a first version.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"parts\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory creates");
    fs::write(dir.path().join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");
    write(dir.path(), FIRST);
    common::found_policy(dir.path(), "founder");
    dir
}

fn write(dir: &Path, policy: &str) {
    fs::write(dir.join("project.inkapolicy"), policy).expect("the policy writes");
}

/// The hash of the version of the policy in the file of `dir`.
fn version(dir: &Path) -> String {
    let argument = inka_core::argument::load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
    let policy = argument.policy_canonical.expect("a policy");
    policy.version.to_string()
}

/// `inka review --policy --path <dir> --as <reviewer>`.
fn review(dir: &Path, reviewer: &str) -> Command {
    let mut command = inka();
    command
        .args(["review", "--policy", "--path"])
        .arg(dir)
        .args(["--as", reviewer]);
    command
}

/// What `review` with `args` prints, which succeeds.
fn said(dir: &Path, reviewer: &str, args: &[&str]) -> String {
    let output = review(dir, reviewer)
        .args(args)
        .output()
        .expect("inka review runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// What `review` with `args` says as it fails with 1.
fn refused(dir: &Path, reviewer: &str, args: &[&str]) -> String {
    let output = review(dir, reviewer)
        .args(args)
        .output()
        .expect("inka review runs");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).expect("UTF-8")
}

/// The last record of `reviewer` in `dir`.
fn last_record(dir: &Path, reviewer: &str) -> Value {
    let text = fs::read_to_string(dir.join(format!("records/{reviewer}.jsonl")))
        .expect("the reviewer has records");
    serde_json::from_str(text.lines().last().expect("a record")).expect("a record is JSON")
}

#[test]
fn the_list_shows_only_the_parts_that_changed_and_writes_nothing() {
    // Arrange: one rule edited and one added, after a formal version.
    let dir = project();
    let path = dir.path();
    let base = version(path);
    write(
        path,
        &format!(
            "{}\naccept objective * {{\n    require: any(2)\n}}\n",
            FIRST.replace("role(lead)", "role(lead) or role(chief)")
        ),
    );
    let now = version(path);
    let store = || {
        fs::read_dir(path.join("records"))
            .expect("the store lists")
            .count()
    };
    let files = store();

    // Act
    let listed = said(path, "carol", &["--list"]);
    let opened = said(path, "carol", &["--list", "--verbose"]);

    // Assert: the one version in force is taken as replaced, and said.
    let rule = "accept * #power";
    let missing = "the acceptances do not meet the rule `accept policy` of that version";
    assert_eq!(
        listed,
        format!(
            "the policy in the file, version {now}, replaces version {base}\n\
             parts that changed: 3\n\n\
             ── [1/3] rule:{rule} ── changed ── acceptances missing ────────────────\n   \
             rule:{rule}: {missing}\n\n  \
             {rule} {{\n-     require: role(lead, 1)\n+     require: role(chief, 1) or role(lead, 1)\n  }}\n\n\
             selects 1 node; the requirement of 1 changes\n\n\
             ── [2/3] rule:accept objective * ── added ── acceptances missing ───────────────\n   \
             rule:accept objective *: {missing}\n\n\
             + accept objective * {{\n+     require: any(2)\n+ }}\n\n\
             selects 1 node; the requirement of 1 changes\n\n\
             ── [3/3] list ── changed ── acceptances missing ────────────────────────────────\n   \
             list: {missing}\n\n  \
             role chief\n  role lead\n  accept * #power\n+ accept objective *\n  accept policy\n"
        )
    );
    // With --verbose, each node whose requirement changes.
    assert!(
        opened.contains(&format!(
            "selects 1 node; the requirement of 1 changes\n  leaf (fiat): the leaf is given\n    \
             before: `{rule}`: role(lead, 1)\n    after: `{rule}`: role(chief, 1) or role(lead, 1)\n"
        )),
        "{opened}"
    );
    assert!(
        opened.contains(
            "  root (objective): the root claim\n    before: the built-in requirement\n    \
             after: `accept objective *`: any(2)\n"
        ),
        "{opened}"
    );
    assert_eq!(store(), files, "the list writes nothing");
}

#[test]
fn each_label_is_recorded_on_a_part_from_the_command_line() {
    // Arrange
    let dir = project();
    let path = dir.path();
    let base = version(path);
    write(path, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let replacing = format!("replacing version {base}");

    // Act / Assert: a hold, which says why.
    let why = refused(path, "erin", &["role:lead", "--hold"]);
    assert_eq!(why, "error: a hold must say why: a comment is required\n");
    let placed = said(
        path,
        "erin",
        &["role:lead", "--hold", "--comment", "why bob?"],
    );
    assert_eq!(
        placed,
        format!("recorded hold of role:lead, {replacing} in records/erin.jsonl\n")
    );
    let hold = last_record(path, "erin");
    assert_eq!(hold["target"], "policy:role:lead");
    assert_eq!(hold["label"], "hold");
    assert_eq!(hold["frontend"], "review-args");
    assert_eq!(hold["policy_hash"], Value::String(base.clone()));

    // The list names the hold, which the first digits then name.
    let listed = said(path, "carol", &["--list"]);
    let id = listed
        .lines()
        .find_map(|line| line.strip_prefix("    hold "))
        .expect("the hold is listed")
        .to_owned();
    assert!(
        listed.contains(&format!(
            "\nholds in force on parts: 1\n  role:lead: on hold by ? erin on the command line: \
             why bob?\n    hold {id}\n"
        )),
        "{listed}"
    );
    let prefix = &id["sha256:".len()..][..10];

    // An abstain on the part, and one on the hold.
    let abstained = said(path, "dave", &["role:lead", "--abstain"]);
    assert_eq!(
        abstained,
        format!("recorded abstain of role:lead, {replacing} in records/dave.jsonl\n")
    );
    let on_the_hold = said(
        path,
        "dave",
        &["--abstain", "--on", prefix, "--comment", "not mine"],
    );
    assert_eq!(
        on_the_hold,
        format!("recorded abstain of {id} (on role:lead), {replacing} in records/dave.jsonl\n")
    );
    assert_eq!(last_record(path, "dave")["re"], Value::String(id.clone()));

    // An accept, which leaves the policy on hold; and the release.
    let accepted = said(path, "carol", &["role:lead", "--accept"]);
    assert_eq!(
        accepted,
        format!("recorded accept of role:lead, {replacing} in records/carol.jsonl\n")
    );
    let released = said(path, "carol", &["--release", prefix, "--comment", "agreed"]);
    assert_eq!(
        released,
        format!("recorded release of {id} (on role:lead), {replacing} in records/carol.jsonl\n")
    );
    let release = last_record(path, "carol");
    assert_eq!(release["label"], "release");
    assert_eq!(release["frontend"], "review-args");

    // The version is formal now, and the list says so.
    let now = version(path);
    assert_eq!(
        said(path, "carol", &["--list"]),
        format!("the policy is accepted: version {now} is formal\n")
    );
}

#[test]
fn a_part_the_policy_does_not_have_and_a_hold_no_part_has_are_refused() {
    // Arrange
    let dir = project();
    let path = dir.path();

    // Act / Assert
    assert_eq!(
        refused(path, "carol", &["role:nobody", "--accept"]),
        "error: the policy has no part `role:nobody`\n"
    );
    assert_eq!(
        refused(path, "carol", &["--release", "aaaaaaaa", "--comment", "x"]),
        "error: no hold has an identifier that starts with aaaaaaaa\n"
    );
    // A hold on a part of a formal version names that version itself.
    let now = version(path);
    assert_eq!(
        said(
            path,
            "erin",
            &["list", "--hold", "--comment", "a rule is missing"]
        ),
        format!(
            "recorded hold of list, on version {now} of the policy, which is formal in \
             records/erin.jsonl\n"
        )
    );
    assert_eq!(last_record(path, "erin")["policy_hash"], Value::String(now));
}

#[test]
fn replaces_states_the_version_by_its_hash_its_first_digits_or_none() {
    // Arrange
    let dir = project();
    let path = dir.path();
    let base = version(path);
    write(path, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let now = version(path);
    let prefix = &base["sha256:".len()..][..8];

    // Act
    let by_digits = said(path, "carol", &["--list", "--replaces", prefix]);
    let restart = said(path, "carol", &["--list", "--replaces", "none"]);
    let recorded = said(
        path,
        "dave",
        &["role:lead", "--accept", "--replaces", "none"],
    );
    let unknown = format!("sha256:{}", "0".repeat(64));

    // Assert
    assert!(
        by_digits.starts_with(&format!(
            "the policy in the file, version {now}, replaces version {base}\n\
             parts that changed: 1\n"
        )),
        "{by_digits}"
    );
    // Under no version every part is one to accept: a restart.
    assert!(
        restart.starts_with(&format!(
            "the policy in the file, version {now}, replaces no version: a restart\n\
             parts that changed: 5\n"
        )),
        "{restart}"
    );
    assert_eq!(
        recorded,
        "recorded accept of role:lead, replacing no version in records/dave.jsonl\n"
    );
    assert_eq!(last_record(path, "dave")["policy_hash"], Value::Null);
    // What is stated is placed to being a formal version, by the core.
    write(path, &FIRST.replace("{ alice }", "{ alice, erin }"));
    let now = version(path);
    assert_eq!(
        refused(path, "carol", &["--list", "--replaces", &unknown]),
        format!(
            "error: the policy in the file cannot replace {unknown}: it is not a formal version \
             of the policy\n"
        )
    );
    assert_eq!(
        refused(
            path,
            "carol",
            &["role:lead", "--accept", "--replaces", &now]
        ),
        format!(
            "error: the policy in the file cannot replace {now}: it is not a formal version of \
             the policy\n"
        )
    );
    assert_eq!(
        refused(path, "carol", &["--list", "--replaces", "latest"]),
        "error: `latest` does not name a version: --replaces takes `none`, the hash of a \
         version, `sha256:` and 64 hex digits, or the first 8 or more of the digits\n"
    );
    assert_eq!(
        refused(path, "carol", &["--list", "--replaces", "ffffffff"]),
        "error: no stored version of the policy has a hash that starts with ffffffff\n"
    );
}

#[test]
fn several_versions_in_force_are_listed_and_none_is_chosen() {
    // Arrange: two versions that each replaced the first, as two branches
    // leave them once merged, and a third change in the file.
    let dir = project();
    let path = dir.path();
    let base: inka_core::hash::ViewHash = version(path).parse().expect("a hash");
    write(path, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let one = version(path);
    common::accept_parts(path, "carol", &["role:lead"], 1, Replaced::Version(base));
    write(path, &FIRST.replace("role(lead)", "any(2)"));
    let other = version(path);
    common::accept_parts(
        path,
        "carol",
        &["rule:accept * #power"],
        1,
        Replaced::Version(base),
    );
    write(
        path,
        &FIRST
            .replace("{ alice }", "{ alice, bob }")
            .replace("role(lead)", "any(2)")
            .replace("{ carol }", "{ carol, dave }"),
    );

    // Act
    let listed = refused(path, "carol", &["--list"]);
    let recorded = refused(path, "carol", &["role:chief", "--accept"]);
    let stated = said(
        path,
        "carol",
        &["role:chief", "--accept", "--replaces", &other],
    );

    // Assert
    let expected = format!(
        "error: the records do not say which version the policy in the file replaces; state it \
         with one of: --replaces {one}, --replaces {other}, --replaces none (a restart)\n"
    );
    assert_eq!(listed, expected);
    assert_eq!(recorded, expected);
    assert_eq!(
        stated,
        format!(
            "recorded accept of role:chief, replacing version {other} in records/carol.jsonl\n"
        )
    );
    // An acceptance names one of them now, and that one is put forward.
    let now = version(path);
    assert!(said(path, "dave", &["--list"]).starts_with(&format!(
        "the policy in the file, version {now}, replaces version {other}\n"
    )),);
}

#[test]
fn a_project_without_a_policy_and_flags_of_the_nodes_are_refused() {
    // Arrange: a project that names no policy.
    let dir = tempfile::tempdir().expect("a temp dir creates");
    let path = dir.path();
    fs::write(
        path.join("inka.toml"),
        "[project]\nname = \"parts\"\n\n\
         [values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(path.join("argument")).expect("the argument directory creates");
    fs::write(path.join("argument").join("arg.inka"), ARGUMENT).expect("the argument writes");
    let no_policy = "error: the project has no policy: there is no part of a policy to record on\n";

    // Act / Assert
    assert_eq!(refused(path, "carol", &["--list"]), no_policy);
    assert_eq!(refused(path, "carol", &["list", "--accept"]), no_policy);
    // What is about nodes does not go with --policy, nor --replaces
    // without it: usage errors.
    for args in [
        vec!["--list", "--tag", "power"],
        vec!["--list", "--state", "on-hold"],
        vec!["--sign-holds"],
        vec!["leaf", "--resolved"],
        vec!["leaf", "--dismiss", "--comment", "x"],
        vec!["--reattach", "aaaaaaaa", "--to", "leaf"],
    ] {
        review(path, "carol").args(&args).assert().code(2);
    }
    inka()
        .args(["review", "--list", "--replaces", "none", "--path"])
        .arg(path)
        .assert()
        .code(2);
}

#[test]
fn the_list_of_another_name_than_the_certificate_is_shown_and_writes_nothing() {
    // Arrange: a changed part that erin has abstained on, with no
    // certificate on her device.
    let dir = project();
    let path = dir.path();
    write(
        path,
        &FIRST.replace("role(lead)", "role(lead) or role(chief)"),
    );
    said(path, "erin", &["rule:accept * #power", "--abstain"]);
    let unsigned = said(path, "erin", &["--list"]);
    assert!(
        unsigned.contains("your last judgement on it: abstain"),
        "{unsigned}"
    );
    let files = || {
        fs::read_dir(path.join("records"))
            .expect("the store lists")
            .count()
    };
    let before = files();

    // Act: the list is asked as erin on a device whose certificate is
    // carol's.
    let config = common::valid_device("carol");
    let listed = inka()
        .env("INKA_CONFIG_DIR", config.path())
        .args(["review", "--policy", "--list", "--path"])
        .arg(path)
        .args(["--as", "erin"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    // Assert: a list records nothing, so the certificate does not refuse
    // the name: it is erin's list, and nothing is written.
    assert_eq!(String::from_utf8(listed).expect("UTF-8"), unsigned);
    assert_eq!(files(), before);
}

#[test]
fn a_device_whose_key_is_gone_records_on_a_part_as_on_a_node_unsigned_and_warned() {
    // Arrange: the certificate of carol on a device, and no key beside it.
    // The command line builds no draft for a key kept elsewhere: such a
    // certificate cannot sign, on a part as on a node.
    let dir = project();
    let path = dir.path();
    write(
        path,
        &FIRST.replace("role(lead)", "role(lead) or role(chief)"),
    );
    let config = common::valid_device("carol");
    fs::remove_file(config.path().join("device_ed25519")).expect("the key file is removed");
    let record = |args: &[&str]| {
        let output = inka()
            .env("INKA_CONFIG_DIR", config.path())
            .args(["review", "--path"])
            .arg(path)
            .args(["--as", "carol"])
            .args(args)
            .output()
            .expect("inka review runs");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stderr).expect("UTF-8")
    };

    // Act: one record on a part, and one on a node.
    let on_a_part = record(&["--policy", "rule:accept * #power", "--accept"]);
    let part = last_record(path, "carol");
    let on_a_node = record(&["leaf", "--accept"]);
    let node = last_record(path, "carol");

    // Assert: both are warned of in the same words and written unsigned;
    // neither is a draft, and the store loads.
    for said in [&on_a_part, &on_a_node] {
        assert!(
            said.contains("warning: the certificate on this device cannot sign: ")
                && said.contains("records are written unsigned, under --as"),
            "{said}"
        );
    }
    assert_eq!(part["target"], "policy:rule:accept * #power");
    assert_eq!(node["target"], "fiat:leaf");
    for record in [&part, &node] {
        assert!(record.get("sig").is_none_or(Value::is_null), "{record}");
        assert!(record.get("cert").is_none_or(Value::is_null), "{record}");
    }
    inka_core::records::load(
        &path.join("records"),
        &inka_core::identity::test_issuer::issuers(),
    )
    .expect("the store loads");
}

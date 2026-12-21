//! Shared helpers for the CLI integration-test binaries.
//!
//! Two fixture roots are in play: the workspace fixtures (`dogfood`, `aocs`)
//! that every crate shares, and the CLI's own broken fixtures used to exercise
//! diagnostic rendering and exit codes.

use std::path::{Path, PathBuf};

/// Directory of a shared workspace fixture, such as `dogfood` or `aocs`.
#[allow(dead_code)]
pub fn workspace_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// A copy of the project at `source` in a temporary directory, outside the
/// repository the tests run in: `inka eval` holds the records of a project
/// against the history of the git repository it is in, and a test of a
/// verdict must not depend on what the checkout has of that history — a
/// shallow clone has no parent of HEAD to read.
#[allow(dead_code)]
pub fn outside_the_repository(source: &Path) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    copy_tree(source, dir.path());
    dir
}

/// Copies every file under `from` to the same place under `to`.
#[allow(dead_code)]
fn copy_tree(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).expect("the fixture lists") {
        let entry = entry.expect("an entry of the fixture");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            std::fs::create_dir(&target).expect("the directory is created");
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("the file is copied");
        }
    }
}

/// Directory of a CLI-local fixture under `tests/fixtures/`.
// Each test binary compiles this module separately, and not every binary
// exercises both fixture roots.
#[allow(dead_code)]
pub fn local_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Rendered output with the path separators of the machine written as `/`,
/// so that one snapshot holds on every operating system: on Windows a
/// diagnostic names `.\argument\main.inka`. For output whose only backslashes
/// are path separators.
#[allow(dead_code)]
pub fn with_forward_slashes(output: &str) -> String {
    output.replace('\\', "/")
}

/// Expected output written with `/`, in the path separators of the machine:
/// the commands that list paths print them as the operating system writes
/// them, `.\argument\leaf.inka` on Windows. For expected text whose only
/// slashes are path separators.
#[allow(dead_code)]
pub fn with_native_separators(expected: &str) -> String {
    expected.replace('/', std::path::MAIN_SEPARATOR_STR)
}

/// A configuration directory holding a device key and its certificate for
/// `reviewer` from the current test issuer, valid from `valid_after` up to
/// `valid_before` (Unix seconds), as `inka auth` leaves them: the
/// certificate with a comment, on a line of its own.
#[allow(dead_code)]
pub fn device(reviewer: &str, valid_after: u64, valid_before: u64) -> tempfile::TempDir {
    device_of(
        reviewer,
        inka_core::identity::Provider::GitHub,
        "1001",
        valid_after,
        valid_before,
    )
}

/// As [`device`], for the account `account` at `provider`.
#[allow(dead_code)]
pub fn device_of(
    reviewer: &str,
    provider: inka_core::identity::Provider,
    account: &str,
    valid_after: u64,
    valid_before: u64,
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    let key = inka_core::identity::test_issuer::device_key(5);
    let mut certificate = inka_core::identity::test_issuer::Grant {
        reviewer,
        provider,
        account,
        display_name: reviewer,
        valid_after,
        valid_before,
    }
    .issue(
        key.public_key(),
        &inka_core::identity::test_issuer::current(),
    );
    certificate.set_comment(format!("{reviewer}@laptop").as_str());
    std::fs::write(
        dir.path().join("device_ed25519"),
        key.to_openssh(ssh_key::LineEnding::LF)
            .expect("the key writes")
            .as_bytes(),
    )
    .expect("the key file writes");
    owner_only(&dir.path().join("device_ed25519"));
    std::fs::write(
        dir.path().join("device_ed25519-cert.pub"),
        format!(
            "{}\n",
            certificate.to_openssh().expect("the certificate writes")
        ),
    )
    .expect("the certificate file writes");
    dir
}

/// Lets only its owner read and change the file at `path`, as a private key
/// must be on Unix.
#[allow(dead_code)]
pub fn owner_only(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .expect("the permissions change");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// A device of `reviewer` whose certificate is valid at any time.
#[allow(dead_code)]
pub fn valid_device(reviewer: &str) -> tempfile::TempDir {
    device(reviewer, 0, u64::MAX)
}

/// Makes the policy of the project of format 3 at `dir` formal as a first
/// version: `founder` accepts each of its parts, under no policy, as the
/// front ends will record it. Until then `inka eval` reports the policy as
/// not accepted, and no record gives its reviewer a role.
#[allow(dead_code)]
pub fn found_policy(dir: &Path, founder: &str) {
    found_parts(dir, founder, usize::MAX);
}

/// Accepts the first `count` parts of the policy of the project of format 3
/// at `dir` as `founder`, under no policy: a first version on its way to
/// being formal.
#[allow(dead_code)]
pub fn found_parts(dir: &Path, founder: &str, count: usize) {
    accept_parts(
        dir,
        founder,
        &[],
        count,
        inka_core::recording::Replaced::None,
    );
}

/// `reviewer` accepts parts of the policy in the file of the project of
/// format 3 at `dir`: of the parts `parts`, every part when none is named,
/// the first `count`. The records state `replaced` as the version the
/// policy in the file replaces.
#[allow(dead_code)]
pub fn accept_parts(
    dir: &Path,
    reviewer: &str,
    parts: &[&str],
    count: usize,
    replaced: inka_core::recording::Replaced,
) {
    use inka_core::recording::{PartOperation, apply_on_part};

    let founder = reviewer;
    let argument = inka_core::argument::load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
    let policy = argument
        .policy_canonical
        .as_ref()
        .expect("the project has a policy");
    let store = inka_core::records::store_dir(dir, argument.view.format);
    let storage = inka_core::storage::WorkingTree::new(dir);
    let reviewer = inka_core::review::Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: founder,
        phase: &argument.manifest.phases.current,
        policy_canonical: Some(policy),
        frontend: inka_core::record::v2::Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let accepted = policy
        .parts
        .iter()
        .filter(|part| parts.is_empty() || parts.contains(&part.name.as_str()))
        .take(count);
    for (part, second) in accepted.zip(0..) {
        let timestamp = format!("2026-12-01T00:00:{second:02}Z")
            .parse()
            .expect("a valid timestamp");
        let operation = PartOperation::Accept {
            part: part.name.clone(),
            comment: None,
        };
        apply_on_part(&reviewer, operation, replaced, timestamp)
            .unwrap_or_else(|error| panic!("{founder} accepts {}: {error}", part.name));
    }
}

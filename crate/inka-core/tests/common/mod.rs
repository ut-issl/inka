//! Shared helpers for the integration-test binaries.
//!
//! Each test binary compiles this module independently, so a helper unused
//! by one binary is expected.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// Root of the checked-in fixture projects.
pub fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

/// Directory of one named fixture project.
pub fn fixture_dir(name: &str) -> PathBuf {
    fixtures_root().join(name)
}

/// Root of the frozen golden vectors, which are append-only.
pub fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden")
}

pub mod format3;

/// The policy file [`phases`] writes.
pub const PHASES_POLICY: &str = "project.inkapolicy";

/// Gives the project at `dir` the phases `M1`, `M2`, with `current` the
/// current one, in a policy that declares nothing else, and makes that
/// policy formal: `inka.toml` names the policy file when it does not yet,
/// and `founder` accepts each part of the policy that changed — as a first
/// version when the project had no policy, and to replace the version that
/// was in the file when it had one.
///
/// A project without a formal policy that declares them has no phases an
/// `until:` can name, and its argument is not established.
pub fn phases(dir: &Path, current: &str) {
    use inka_core::argument::load_argument;
    use inka_core::recording::{PartOperation, Replaced, apply_on_part};

    let manifest = dir.join("inka.toml");
    let text = std::fs::read_to_string(&manifest).expect("the manifest reads");
    let before = if text.contains("[policy]") {
        load_argument(dir)
            .ok()
            .and_then(|argument| argument.policy_canonical)
    } else {
        std::fs::write(
            &manifest,
            format!("{text}\n[policy]\nfile = \"{PHASES_POLICY}\"\n"),
        )
        .expect("the manifest writes");
        None
    };
    std::fs::write(
        dir.join(PHASES_POLICY),
        format!("phases {{ M1, M2 }}\ncurrent {current}\n"),
    )
    .expect("the policy writes");

    let argument = load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics));
    let policy = argument.policy_canonical.as_ref().expect("a policy");
    let store = dir.join(inka_core::records::RECORDS_DIR);
    let storage = inka_core::storage::WorkingTree::new(dir);
    let reviewer = inka_core::review::Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: "founder",
        phase: &argument.manifest.phases.current,
        policy_canonical: Some(policy),
        frontend: inka_core::record::v2::Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let replaced = before
        .as_ref()
        .map_or(Replaced::None, |before| Replaced::Version(before.version));
    let changed = policy.parts.iter().filter(|part| {
        before
            .as_ref()
            .is_none_or(|before| !before.parts.contains(part))
    });
    for part in changed {
        let operation = PartOperation::Accept {
            part: part.name.clone(),
            comment: None,
        };
        let timestamp = "2026-12-06T00:00:00Z".parse().expect("a valid timestamp");
        apply_on_part(&reviewer, operation, replaced, timestamp)
            .unwrap_or_else(|error| panic!("founder accepts {}: {error}", part.name));
    }
}

/// The fields of a record v3 on a node that says what `fields`, those of a
/// record v2, say: it names no phase when `phase` is empty, as in a project
/// without phases.
pub fn of_v3(fields: inka_core::record::v2::RecordFields) -> inka_core::record::v3::NodeFields {
    inka_core::record::v3::NodeFields {
        target: fields.target,
        view_hash: fields.view_hash,
        side: fields.side,
        label: fields.label,
        comment: fields.comment,
        re: fields.re,
        ancestors: fields.ancestors,
        tags: fields.tags,
        reviewer: fields.approver,
        timestamp: fields.timestamp,
        phase: (!fields.phase.is_empty()).then_some(fields.phase),
        until: fields.until,
        policy_hash: fields.policy_hash,
        frontend: fields.frontend,
        signature: fields.signature,
    }
}

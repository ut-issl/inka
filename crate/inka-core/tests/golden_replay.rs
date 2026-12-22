//! The replays of `inka_core::golden`, which the core built as Wasm runs
//! too, pass natively on every frozen vector of the view hash, of the
//! record and of the policy, and fail on a vector whose recorded value is
//! changed.

use std::fs;
use std::path::PathBuf;

use inka_core::golden::{replay_policy, replay_record, replay_view_hash};

mod common;
use common::golden_dir;

fn vectors(dir: &str) -> Vec<(PathBuf, String)> {
    let dir = golden_dir().join(dir);
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{} should be readable: {error}", dir.display()))
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).expect("a vector reads");
            (path, text)
        })
        .collect()
}

#[test]
fn every_view_hash_vector_replays() {
    let vectors = vectors("hash/view");
    assert_ne!(vectors.len(), 0);
    for (path, text) in vectors {
        replay_view_hash(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

#[test]
fn every_record_vector_replays() {
    let vectors = vectors("record/version-3");
    assert_ne!(vectors.len(), 0);
    for (path, text) in vectors {
        replay_record(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

#[test]
fn the_record_vectors_replayed_are_on_nodes_and_on_parts() {
    // The replay reads a record of either kind, so both are among what it
    // is handed.
    let vectors = vectors("record/version-3");
    for kind in ["node-", "part-"] {
        assert!(
            vectors.iter().any(|(path, _)| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(kind))
            }),
            "no vector is named `{kind}*`"
        );
    }
}

#[test]
fn every_policy_vector_replays() {
    let vectors = vectors("policy/canonical");
    assert_ne!(vectors.len(), 0);
    for (path, text) in vectors {
        replay_policy(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

#[test]
fn a_vector_whose_recorded_value_is_changed_fails() {
    let (_, hash) = &vectors("hash/view")[0];
    let changed = hash.replacen("view_hash = \"sha256:", "view_hash = \"sha256:0", 1);
    assert_ne!(&changed, hash);
    let error = replay_view_hash(&changed).expect_err("the changed vector fails");
    assert!(error.contains("hashes to"), "{error}");

    let (_, record) = &vectors("record/version-3")[0];
    let changed = record.replacen("id = \"sha256:", "id = \"sha256:f", 1);
    assert_ne!(&changed, record);
    let error = replay_record(&changed).expect_err("the changed vector fails");
    assert!(error.contains("the identifier is"), "{error}");
}

#[test]
fn a_vector_whose_normalized_description_alone_is_changed_fails() {
    let (_, hash) = &vectors("hash/view")[0];
    let changed = hash.replacen("normalized = \"", "normalized = \"x", 1);
    assert_ne!(&changed, hash);
    let error = replay_view_hash(&changed).expect_err("the changed vector fails");
    assert!(error.contains("normalizes to"), "{error}");
}

#[test]
fn a_vector_whose_canonical_bytes_alone_are_changed_fails() {
    let (_, record) = &vectors("record/version-3")[0];
    let changed = record.replacen("canonical = \"{", "canonical = \"{ ", 1);
    assert_ne!(&changed, record);
    let error = replay_record(&changed).expect_err("the changed vector fails");
    assert!(error.contains("the canonical bytes are"), "{error}");
}

#[test]
fn a_hash_vector_without_its_tags_fails() {
    // Every vector records its tags, empty when the node has none.
    let (_, hash) = &vectors("hash/view")[0];
    let kept: Vec<&str> = (hash.lines())
        .filter(|line| !line.starts_with("tags = "))
        .collect();
    let without = kept.join("\n");
    assert_ne!(&without, hash);
    let error = replay_view_hash(&without).expect_err("a vector without tags fails");
    assert!(error.contains("`tags`"), "{error}");
}

#[test]
fn a_policy_vector_whose_recorded_value_is_changed_fails() {
    let (_, policy) = &vectors("policy/canonical")[0];

    let changed = policy.replacen("version = \"sha256:", "version = \"sha256:0", 1);
    assert_ne!(&changed, policy);
    let error = replay_policy(&changed).expect_err("the changed vector fails");
    assert!(error.contains("the version hashes to"), "{error}");

    let changed = policy.replacen("hash = \"sha256:", "hash = \"sha256:0", 1);
    assert_ne!(&changed, policy);
    let error = replay_policy(&changed).expect_err("the changed vector fails");
    assert!(error.contains("the parts are"), "{error}");
}

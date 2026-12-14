//! The replays of `inka_core::golden`, which the core built as Wasm runs
//! too, pass on every frozen vector natively, and fail on a vector whose
//! recorded value is changed.

use std::fs;
use std::path::PathBuf;

use inka_core::golden::{replay_hash_v2, replay_record_v2};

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
fn every_hash_vector_replays() {
    let vectors = vectors("hash/v2");
    assert_ne!(vectors.len(), 0);
    for (path, text) in vectors {
        replay_hash_v2(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

#[test]
fn every_record_vector_replays() {
    let vectors = vectors("record/v2");
    assert_ne!(vectors.len(), 0);
    for (path, text) in vectors {
        replay_record_v2(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

#[test]
fn a_vector_whose_recorded_value_is_changed_fails() {
    let (_, hash) = &vectors("hash/v2")[0];
    let changed = hash.replacen("view_hash = \"sha256:", "view_hash = \"sha256:0", 1);
    assert!(replay_hash_v2(&changed).is_err());

    let (_, record) = &vectors("record/v2")[0];
    let changed = record.replacen("id = \"sha256:", "id = \"sha256:f", 1);
    assert!(replay_record_v2(&changed).is_err());
}

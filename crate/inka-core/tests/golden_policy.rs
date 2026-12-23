//! Replays the frozen policy vectors.
//!
//! The vectors under `tests/golden/policy/canonical/` freeze the canonical form of a
//! policy and the hashes of its parts and versions. The directory is
//! append-only like the rest of `tests/golden`, and a failure here is never
//! fixed by updating a file: see `golden.rs`.
//!
//! The recorded hashes were not produced by the code under test: they were
//! computed by a separate program from the recorded texts and the rule in
//! `policy-language.md` → Hashes.

use std::fs;
use std::path::PathBuf;

use inka_core::policy::{self, canonical};
use inka_core::source::SourceMap;
use serde::Deserialize;

mod common;
use common::golden_dir;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vector {
    policy: String,
    canonical: String,
    version: String,
    parts: Vec<Part>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    name: String,
    text: String,
    hash: String,
}

fn vectors() -> Vec<PathBuf> {
    let dir = golden_dir().join("policy/canonical");
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("the policy golden directory should exist")
        .map(|entry| {
            entry
                .expect("the golden directory should be readable")
                .path()
        })
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect();
    paths.sort();
    paths
}

#[test]
fn every_policy_vector_replays() {
    let paths = vectors();
    assert!(!paths.is_empty(), "there should be policy vectors");
    for path in paths {
        // Arrange
        let text = fs::read_to_string(&path).expect("a golden vector should be readable");
        let vector: Vector = toml::from_str(&text).expect("a golden vector should parse");
        let mut map = SourceMap::new();
        let file_id = map.add_file(path.clone(), vector.policy.clone());

        // Act
        let parse = policy::parse(file_id, &vector.policy);
        let actual = canonical::canonical(&parse.policy);

        // Assert
        let name = path.display();
        assert!(parse.errors.is_empty(), "{name}: {:?}", parse.errors);
        assert_eq!(actual.text, vector.canonical, "{name}: canonical form");
        assert_eq!(
            actual.version.to_string(),
            vector.version,
            "{name}: version"
        );
        let parts: Vec<(String, String, String)> = actual
            .parts
            .iter()
            .map(|part| (part.name.clone(), part.text.clone(), part.hash.to_string()))
            .collect();
        let expected: Vec<(String, String, String)> = vector
            .parts
            .into_iter()
            .map(|part| (part.name, part.text, part.hash))
            .collect();
        assert_eq!(parts, expected, "{name}: parts");
    }
}

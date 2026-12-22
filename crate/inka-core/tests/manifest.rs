//! Parses the checked-in `inka.toml` project files and asserts their content.

use std::fs;
use std::path::Path;

use inka_core::manifest::parse_manifest;

mod common;

#[test]
fn dogfood_manifest_deserializes_into_manifest() {
    // Arrange
    let path = common::fixture_dir("dogfood").join("inka.toml");
    let text = fs::read_to_string(&path).expect("dogfood inka.toml should read");

    // Act
    let manifest = parse_manifest(&text).expect("dogfood inka.toml should parse");

    // Assert
    assert_eq!(manifest.project.name, "inka-dogfood");
    // The phases are those of the policy the manifest names, which the
    // loader reads: the manifest holds none.
    assert!(manifest.phases.is_empty());
    assert_eq!(
        manifest.policy.map(|policy| policy.file),
        Some(Path::new("project.inkapolicy").to_path_buf())
    );
    assert_eq!(manifest.values.files, [Path::new("values.toml")]);
    let evidence = manifest
        .evidence
        .expect("dogfood imports its capsula-delivered test evidence (#75)");
    assert_eq!(evidence.files, [Path::new("evidence/test-evidence.json")]);
}

/// A minimal manifest body the evidence tests extend.
const MINIMAL: &str = "[project]\nname = \"p\"\n\n[values]\nfiles = []\n";

#[test]
fn parses_an_evidence_section_with_manifest_relative_files() {
    // Arrange
    let text = format!("{MINIMAL}\n[evidence]\nfiles = [\"evidence/tests.json\"]\n");

    // Act
    let manifest = parse_manifest(&text).expect("an evidence section should parse");

    // Assert
    let evidence = manifest.evidence.expect("the section should be present");
    assert_eq!(evidence.files, [Path::new("evidence/tests.json")]);
}

#[test]
fn rejects_unknown_keys_in_the_evidence_section() {
    // Arrange: a typo'd key must fail loudly, like everywhere else in the manifest.
    let text = format!("{MINIMAL}\n[evidence]\nfile = [\"evidence/tests.json\"]\n");

    // Act & Assert
    assert!(
        parse_manifest(&text).is_err(),
        "`file` is not a known evidence key"
    );
}

//! `inka.toml` project manifest: loading configuration, deserialized from
//! TOML.
//!
//! Unknown keys are rejected (`deny_unknown_fields`) so a typo fails loudly
//! instead of being silently ignored. Which files form the argument is not
//! configuration — `argument/` is read by convention — so the manifest stays
//! small: the policy file, which declares the phases, and where to find
//! values files.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

/// The parsed contents of an `inka.toml` file.
///
/// `[project]` and `[values]` are required. The phases are not written
/// here: they are declared in the policy that `[policy]` names
/// (`docs/en/design/policy-language.md`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub project: ProjectSection,
    /// The phases of the project: the `phases` and `current` of the policy,
    /// which the loader puts here, and none when the project has no policy
    /// or its policy declares none.
    #[serde(skip)]
    pub phases: PhasesSection,
    /// The policy of the project, when it has one.
    #[serde(default)]
    pub policy: Option<PolicySection>,
    pub values: ValuesSection,
    /// Absent when the project imports no test evidence.
    #[serde(default)]
    pub evidence: Option<EvidenceSection>,
}

/// The `[project]` section. `name` is only used for display today.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSection {
    pub name: String,
    /// The version of inka the project uses, when it names one. An inka of
    /// another version computes nothing for the project: see
    /// [`require_running_version`]. A project that names none is
    /// computed by whichever inka reads it.
    #[serde(default, rename = "inka-version")]
    pub inka_version: Option<String>,
}

/// The version of the inka that is running, as a project names it in
/// `project.inka-version`.
///
/// Every crate of the workspace carries the same version, so the core's own
/// is the version of the binary that links it.
pub const RUNNING_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A project names a version of inka other than the one that is running.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "the project uses inka {project}, and this is inka {running}: \
     run inka {project}, or change project.inka-version"
)]
pub struct VersionMismatch {
    /// The version `inka.toml` names.
    pub project: String,
    /// The version of the running inka.
    pub running: String,
}

/// Checks the version the text of an `inka.toml` names, apart from everything
/// else the manifest says.
///
/// The version decides whether this inka may read the rest at all, so it is
/// looked up before the manifest is validated: a manifest that another
/// version would accept and this one rejects — an unknown key, an empty
/// phase order — is still refused for its version, not for that. Text that is
/// not TOML, or that names no version or a malformed one, passes here and is
/// judged by [`parse_manifest`].
///
/// # Errors
///
/// Returns a [`VersionMismatch`] naming both versions when the text names a
/// well-formed version that is not [`RUNNING_VERSION`].
pub fn require_running_version(text: &str) -> Result<(), VersionMismatch> {
    require_version(text, RUNNING_VERSION)
}

/// The version of inka the manifest `text` names in `project.inka-version`,
/// when it names one written as a version; read before, and whatever, the
/// rest of the manifest says, as [`require_running_version`] reads it.
#[must_use]
pub fn declared_version(text: &str) -> Option<String> {
    text.parse::<toml::Table>()
        .ok()
        .and_then(|table| {
            table
                .get("project")?
                .get("inka-version")?
                .as_str()
                .map(str::to_owned)
        })
        .filter(|version| is_version(version))
}

fn require_version(text: &str, running: &str) -> Result<(), VersionMismatch> {
    match declared_version(text) {
        Some(project) if project != running => Err(VersionMismatch {
            project,
            running: running.to_string(),
        }),
        _ => Ok(()),
    }
}

/// Whether `text` has the shape of a version of inka: `MAJOR.MINOR.PATCH`,
/// optionally followed by `-` and a pre-release tag of letters, digits, dots
/// and hyphens. Leading zeros are not allowed in the three numbers, so a
/// version has one spelling and comparing two is comparing their text.
fn is_version(text: &str) -> bool {
    let (core, pre_release) = match text.split_once('-') {
        Some((core, pre_release)) => (core, Some(pre_release)),
        None => (text, None),
    };
    let numbers: Vec<&str> = core.split('.').collect();
    let numbers_ok = numbers.len() == 3
        && numbers.iter().all(|number| {
            !number.is_empty()
                && number.bytes().all(|byte| byte.is_ascii_digit())
                && (*number == "0" || !number.starts_with('0'))
        });
    let pre_release_ok = pre_release.is_none_or(|tag| {
        !tag.is_empty()
            && tag
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    });
    numbers_ok && pre_release_ok
}

/// The phases of a project: their total order and the current one, as its
/// policy declares them. A project without a policy, or whose policy
/// declares no phases, has none: the order is empty and the current phase is
/// blank.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhasesSection {
    pub order: Vec<String>,
    pub current: String,
}

impl PhasesSection {
    /// Whether the project has phases at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Maps each phase name to its ordinal in `order`, so later passes compare
    /// phases by index without re-scanning the list. Keys borrow from `self`.
    #[must_use]
    pub fn phase_index(&self) -> HashMap<&str, usize> {
        self.order
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str(), index))
            .collect()
    }
}

/// The `[policy]` section: the policy file, relative to the manifest's
/// directory.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySection {
    pub file: PathBuf,
}

impl PolicySection {
    /// Why the project is not loaded with this policy file, as far as the
    /// path alone says: it is absolute, has a `..` component, or is under
    /// the store of the records. That it names a directory is found when
    /// it is read ([`ManifestError::PolicyFileIsDirectory`]).
    ///
    /// The check against the history reads the policy file of a commit as
    /// one file, by its path from the project directory, beside what the
    /// commit holds under `records/` ([`crate::history`]). A path is read
    /// from a commit with everything under it, and a reading fails when
    /// one file of it is not in the repository. So a policy file among the
    /// records would have its absence leave the record lines uncompared,
    /// and a directory, or a name a `..` steps back over, would have a
    /// file below it that a clone lacks leave the versions unchecked.
    ///
    /// This is held of the project that is loaded, and not by
    /// [`parse_manifest`]: the manifest of an earlier commit is read as it
    /// was written, by whichever inka.
    ///
    /// # Errors
    ///
    /// Returns the [`ManifestError`] that names the path and says why.
    pub fn require_one_file_beside_the_records(&self) -> Result<(), ManifestError> {
        let file = || self.file.display().to_string();
        let mut names = self
            .file
            .components()
            .filter_map(|component| match component {
                Component::CurDir => None,
                other => Some(other),
            });
        let first = names.next();
        if matches!(first, Some(Component::RootDir | Component::Prefix(_))) {
            return Err(ManifestError::PolicyFileAbsolute { file: file() });
        }
        if first
            .into_iter()
            .chain(names)
            .any(|name| name == Component::ParentDir)
        {
            return Err(ManifestError::PolicyFileThroughParent { file: file() });
        }
        if first.is_some_and(|name| name.as_os_str() == Path::new(crate::records::RECORDS_DIR)) {
            return Err(ManifestError::PolicyFileInRecords { file: file() });
        }
        Ok(())
    }
}

/// The `[values]` section: TOML files resolving `{$var}` in descriptions.
///
/// Paths are relative to the manifest's directory; joining them onto a base
/// directory is the loader's job, not the parser's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValuesSection {
    pub files: Vec<PathBuf>,
}

/// The optional `[evidence]` section: test evidence JSON files to import.
///
/// Paths are relative to the manifest's directory, like `values.files`, and
/// joining them is the loader's job. The delivery machinery (capsula) is
/// responsible for the files being present and current; the manifest only
/// names where they are expected.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSection {
    pub files: Vec<PathBuf>,
}

/// A reason an `inka.toml` file was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("invalid inka.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("project.name must not be empty")]
    EmptyProjectName,
    #[error("project.inka-version `{value}` is not a version: write it as in `0.1.2`")]
    MalformedInkaVersion { value: String },
    /// The policy file is named by an absolute path
    /// ([`PolicySection::require_one_file_beside_the_records`]).
    #[error(
        "policy.file `{file}` is an absolute path: the check against the history reads the \
         policy file from the commits of the project, by its path from the project directory; \
         name the file by that path"
    )]
    PolicyFileAbsolute { file: String },
    /// The policy file is named through a `..`.
    #[error(
        "policy.file `{file}` has a `..` component: the check against the history reads the \
         policy file of a commit as one file beside the records, and a name that `..` steps \
         back over is read with everything under it, so one file missing there would leave \
         the versions of the policy unchecked; name the file by its path from the project \
         directory, without `..`"
    )]
    PolicyFileThroughParent { file: String },
    /// The policy file is named under the store of the records.
    #[error(
        "policy.file `{file}` is under `records/`: the check against the history reads the \
         policy file of a commit as one file beside the records, and with the policy file \
         among the records, one missing file would leave the record lines unchecked; name a \
         file outside `records/`"
    )]
    PolicyFileInRecords { file: String },
    /// The policy file named is a directory: found when it is read, by
    /// the loader of the project.
    #[error(
        "policy.file `{file}` is a directory: the check against the history reads the policy \
         file of a commit as one file beside the records, and a directory is read with \
         everything under it, so one file missing there would leave the versions of the \
         policy unchecked; name the policy file itself"
    )]
    PolicyFileIsDirectory { file: String },
}

/// Parses and validates the text of an `inka.toml` file.
///
/// # Errors
///
/// Returns a [`ManifestError`] when the TOML is malformed, contains unknown
/// keys, has an empty or blank `project.name`, or names a
/// `project.inka-version` that is not written as a version.
///
/// The phases are those of the policy, which the manifest does not read:
/// they are empty here until the loader reads the policy.
pub fn parse_manifest(text: &str) -> Result<Manifest, ManifestError> {
    let manifest: Manifest = toml::from_str(text)?;
    validate(&manifest)?;
    Ok(manifest)
}

fn validate(manifest: &Manifest) -> Result<(), ManifestError> {
    if manifest.project.name.trim().is_empty() {
        return Err(ManifestError::EmptyProjectName);
    }

    if let Some(version) = &manifest.project.inka_version
        && !is_version(version)
    {
        return Err(ManifestError::MalformedInkaVersion {
            value: version.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a manifest from per-section body lines; `None` omits the section.
    fn manifest_text(project: Option<&str>, values: Option<&str>) -> String {
        let sections = [
            project.map(|body| format!("[project]\n{body}\n")),
            values.map(|body| format!("[values]\n{body}\n")),
        ];
        sections.into_iter().flatten().collect()
    }

    const PROJECT: &str = "name = \"demo\"";
    const VALUES: &str = "files = [\"values.toml\", \"extra.toml\"]";

    #[test]
    fn parses_manifest_with_all_sections() {
        // Arrange
        let text = format!(
            "{}\n[policy]\nfile = \"project.inkapolicy\"\n",
            manifest_text(Some(PROJECT), Some(VALUES))
        );

        // Act
        let manifest = parse_manifest(&text).expect("full manifest should parse");

        // Assert: no phases until the loader reads the policy.
        assert_eq!(manifest.project.name, "demo");
        assert!(manifest.phases.is_empty());
        assert_eq!(
            manifest.policy.map(|policy| policy.file),
            Some(PathBuf::from("project.inkapolicy"))
        );
        assert_eq!(
            manifest.values.files,
            [PathBuf::from("values.toml"), PathBuf::from("extra.toml")]
        );
    }

    #[test]
    fn a_policy_file_is_named_as_one_file_beside_the_records() {
        // Arrange
        let named = |file: &str| PolicySection {
            file: PathBuf::from(file),
        };
        let refused = |file: &str| {
            named(file)
                .require_one_file_beside_the_records()
                .expect_err("the path is refused")
        };
        let of = |file: &str| file.to_owned();

        // Act & Assert: a path from the project directory holds, in a
        // directory too, and so does a name that only starts as `records`
        // does.
        for file in [
            "project.inkapolicy",
            "./project.inkapolicy",
            "config/project.inkapolicy",
            "config/records/project.inkapolicy",
            "records.inkapolicy",
        ] {
            assert_eq!(named(file).require_one_file_beside_the_records(), Ok(()));
        }
        for file in [
            "records/project.inkapolicy",
            "./records/project.inkapolicy",
            "records/policies/project.inkapolicy",
            "records",
        ] {
            assert_eq!(
                refused(file),
                ManifestError::PolicyFileInRecords { file: of(file) }
            );
        }
        // A `..` is refused wherever it leads: back to the file, out of
        // the project, or into the records.
        for file in [
            "sub/../project.inkapolicy",
            "../project.inkapolicy",
            "../../elsewhere/project.inkapolicy",
            "sub/../records/project.inkapolicy",
            "records/../project.inkapolicy",
        ] {
            assert_eq!(
                refused(file),
                ManifestError::PolicyFileThroughParent { file: of(file) }
            );
        }
        let absolute = if cfg!(windows) {
            "C:\\project.inkapolicy"
        } else {
            "/project.inkapolicy"
        };
        assert_eq!(
            refused(absolute),
            ManifestError::PolicyFileAbsolute { file: of(absolute) }
        );
    }

    #[test]
    fn a_manifest_reads_whatever_policy_file_it_names() {
        // Arrange: the path is held of the project that is loaded, and a
        // manifest of an earlier commit reads as it was written.
        let text = format!(
            "{}\n[policy]\nfile = \"sub/../records/project.inkapolicy\"\n",
            manifest_text(Some(PROJECT), Some(VALUES))
        );

        // Act
        let manifest = parse_manifest(&text).expect("the manifest reads");

        // Assert
        assert_eq!(
            manifest.policy.map(|policy| policy.file),
            Some(PathBuf::from("sub/../records/project.inkapolicy"))
        );
    }

    #[test]
    fn a_policy_is_optional() {
        let manifest = parse_manifest(&manifest_text(Some(PROJECT), Some(VALUES)))
            .expect("a policy is optional");
        assert!(manifest.policy.is_none());
        assert!(manifest.phases.is_empty());
    }

    #[test]
    fn inka_version_is_absent_when_the_manifest_does_not_say() {
        // Arrange
        let text = manifest_text(Some(PROJECT), Some(VALUES));

        // Act
        let manifest = parse_manifest(&text).expect("manifest should parse");

        // Assert: and a project naming no version accepts any.
        assert_eq!(manifest.project.inka_version, None);
        assert_eq!(require_version(&text, "9.9.9"), Ok(()));
    }

    #[test]
    fn reads_the_inka_version() {
        for version in ["0.0.9", "1.20.300", "1.0.0-rc.1", "0.1.0-alpha-2"] {
            // Arrange
            let project = format!("{PROJECT}\ninka-version = \"{version}\"");
            let text = manifest_text(Some(&project), Some(VALUES));

            // Act
            let manifest = parse_manifest(&text).expect("a version should parse");

            // Assert
            assert_eq!(manifest.project.inka_version.as_deref(), Some(version));
        }
    }

    #[test]
    fn rejects_an_inka_version_that_is_not_written_as_a_version() {
        for value in [
            "", "1", "1.2", "1.2.3.4", "v1.2.3", "1.02.3", "1.2.x", "1.2.3-", "^1.2.3", "1.2.3 ",
        ] {
            // Arrange
            let project = format!("{PROJECT}\ninka-version = \"{value}\"");
            let text = manifest_text(Some(&project), Some(VALUES));

            // Act
            let error = parse_manifest(&text).expect_err("a malformed version should be rejected");

            // Assert
            assert_eq!(
                error,
                ManifestError::MalformedInkaVersion {
                    value: value.to_string()
                }
            );
        }
    }

    #[test]
    fn the_running_version_must_be_the_one_the_project_names() {
        // Arrange
        let project = format!("{PROJECT}\ninka-version = \"1.2.3\"");
        let text = manifest_text(Some(&project), Some(VALUES));
        parse_manifest(&text).expect("manifest should parse");

        // Act & Assert: the same version passes; any other is named with it.
        assert_eq!(require_version(&text, "1.2.3"), Ok(()));
        let mismatch =
            require_version(&text, "1.2.4").expect_err("another version should be refused");
        assert_eq!(mismatch.project, "1.2.3");
        assert_eq!(mismatch.running, "1.2.4");
        let message = mismatch.to_string();
        assert!(message.contains("inka 1.2.3"));
        assert!(message.contains("inka 1.2.4"));
    }

    #[test]
    fn another_version_is_refused_whatever_else_the_manifest_gets_wrong() {
        // Arrange: a table and a key this inka does not know, and a missing
        // section, each beside a version that is not the running one.
        let version = "inka-version = \"1.2.3\"";
        let texts = [
            format!(
                "{}\n[extras]\nlocation = \"x\"\n",
                manifest_text(Some(&format!("{PROJECT}\n{version}")), Some(VALUES))
            ),
            manifest_text(
                Some(&format!("{PROJECT}\n{version}\nnew-key = true")),
                Some(VALUES),
            ),
            manifest_text(Some(&format!("{PROJECT}\n{version}")), None),
        ];

        for text in texts {
            // Act & Assert: the manifest itself is invalid, and the version
            // is still what is reported.
            parse_manifest(&text).expect_err("the manifest should be invalid");
            let mismatch =
                require_version(&text, "1.2.4").expect_err("the version should be refused");
            assert_eq!(mismatch.project, "1.2.3");
            assert_eq!(require_version(&text, "1.2.3"), Ok(()));
        }
    }

    #[test]
    fn text_that_names_no_usable_version_is_left_to_the_parser() {
        for text in [
            "not toml at all [",
            "[project]\nname = \"demo\"\n",
            "[project]\ninka-version = \"latest\"\n",
            "[project]\ninka-version = 3\n",
        ] {
            assert_eq!(require_version(text, "1.2.4"), Ok(()));
        }
    }

    #[test]
    fn the_running_version_is_written_as_a_version() {
        assert!(is_version(RUNNING_VERSION));
    }

    #[test]
    fn rejects_missing_project_section() {
        // Arrange
        let text = manifest_text(None, Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("missing [project] should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("project"));
    }

    #[test]
    fn rejects_missing_values_section() {
        // Arrange
        let text = manifest_text(Some(PROJECT), None);

        // Act
        let error = parse_manifest(&text).expect_err("missing [values] should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("values"));
    }

    #[test]
    fn rejects_unknown_top_level_key() {
        for (table, body) in [
            ("extras", "location = \"x\""),
            ("phases", "order = [\"M0\"]\ncurrent = \"M0\""),
        ] {
            // Arrange
            let text = format!(
                "{}\n[{table}]\n{body}\n",
                manifest_text(Some(PROJECT), Some(VALUES))
            );

            // Act
            let error = parse_manifest(&text).expect_err("unknown section should be rejected");

            // Assert
            assert!(matches!(error, ManifestError::Toml(_)));
            assert!(
                error
                    .to_string()
                    .contains(&format!("unknown field `{table}`")),
                "{error}"
            );
        }
    }

    #[test]
    fn rejects_unknown_key_inside_project_section() {
        for (key, line) in [("owner", "owner = \"x\""), ("format", "format = 2")] {
            // Arrange
            let project = format!("{PROJECT}\n{line}");
            let text = manifest_text(Some(&project), Some(VALUES));

            // Act
            let error = parse_manifest(&text).expect_err("typoed key should be rejected");

            // Assert
            assert!(matches!(error, ManifestError::Toml(_)));
            assert!(
                error
                    .to_string()
                    .contains(&format!("unknown field `{key}`")),
                "{error}"
            );
        }
    }

    #[test]
    fn rejects_unknown_key_inside_values_section() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            Some("files = [\"values.toml\"]\nformat = \"json\""),
        );

        // Act
        let error = parse_manifest(&text).expect_err("typoed key should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("format"));
    }

    #[test]
    fn rejects_blank_project_name() {
        // Arrange
        let text = manifest_text(Some("name = \"  \""), Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("blank project.name should be rejected");

        // Assert
        assert_eq!(error, ManifestError::EmptyProjectName);
    }

    #[test]
    fn phase_index_maps_names_to_ordinals() {
        // Arrange
        let phases = PhasesSection {
            order: vec!["M0".to_owned(), "M1".to_owned()],
            current: "M0".to_owned(),
        };

        // Act
        let index = phases.phase_index();

        // Assert
        assert_eq!(index.get("M0"), Some(&0));
        assert_eq!(index.get("M1"), Some(&1));
        assert_eq!(index.get("M2"), None);
    }
}

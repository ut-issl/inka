//! `inka.toml` project manifest: rule-side state (current phase) and loading
//! configuration, deserialized from TOML.
//!
//! Unknown keys are rejected (`deny_unknown_fields`) so a typo fails loudly
//! instead of being silently ignored. Which files form the argument is not
//! configuration — `argument/` is read by convention — so the manifest stays
//! small: the phase order (needed for phase comparison), the current phase,
//! and where to find values files.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;

/// The parsed contents of an `inka.toml` file.
///
/// `[project]` and `[values]` are required. `[phases]` is required in format
/// 2 and an error in format 3, whose phases are declared in the policy that
/// `[policy]` names (`docs/en/design/policy-language.md`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub project: ProjectSection,
    /// The phases of the project: `[phases]` in format 2; in format 3 the
    /// `phases` and `current` of the policy, which the loader puts here, and
    /// none when the project has no policy or its policy declares none.
    #[serde(skip)]
    pub phases: PhasesSection,
    /// `[phases]` as written, which only format 2 may have.
    #[serde(rename = "phases", default)]
    declared_phases: Option<PhasesSection>,
    /// The policy of a project of format 3, when it has one.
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
    /// How the project's hashes and records are laid out. A manifest that
    /// does not say is format 2, the one format there is.
    #[serde(default)]
    pub format: Format,
    /// The version of inka the project uses, when it names one. An inka of
    /// another version computes nothing for the project: see
    /// [`require_running_version`]. A project that names none is
    /// computed by whichever inka reads it.
    #[serde(default, rename = "inka-version")]
    pub inka_version: Option<String>,
}

/// The layout of a project's hashes and records, named by `project.format`.
///
/// Format 2 has the hash v2 and the record v2. Format 3 adds the policy
/// (`docs/en/design/policy-language.md`) and the hash v3, which holds the
/// tags of a node, and the record v3, which can be on a part of the policy;
/// it is built a piece at a time and is experimental until it is complete.
/// The manifest refuses format 1 with
/// how to move ([`FORMAT_1_MOVED`]). The format is not the version of inka —
/// it says how records and hashes are laid out, not which release computes
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(try_from = "i64")]
pub enum Format {
    /// The hash v2 and the record v2.
    #[default]
    V2,
    /// The policy, the hash v3 and the record v3. Experimental.
    V3,
}

impl Format {
    /// Whether the format is still being built, so that `check` says so.
    #[must_use]
    pub const fn is_experimental(self) -> bool {
        matches!(self, Self::V3)
    }

    /// The number `inka.toml` names the format by.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::V2 => 2,
            Self::V3 => 3,
        }
    }
}

/// What a project that names format 1 is told: how to move to format 2.
pub const FORMAT_1_MOVED: &str = "format 1 is no longer read: write `format = 2` in inka.toml, \
     write `supporters:` where the argument says `children:`, and make the records again under \
     `records/` with `inka review`; see \
     https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-2/";

impl TryFrom<i64> for Format {
    type Error = String;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        match value {
            1 => Err(FORMAT_1_MOVED.to_owned()),
            2 => Ok(Self::V2),
            3 => Ok(Self::V3),
            other => Err(format!(
                "unknown project format {other}: this inka knows formats 2 and 3"
            )),
        }
    }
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

/// The phases of a project: their total order and the current one. In
/// format 2 this is the `[phases]` section. A project of format 3 without a
/// policy, or whose policy declares no phases, has none: the order is empty
/// and the current phase is blank.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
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

/// The `[policy]` section of a project of format 3: the policy file, relative
/// to the manifest's directory.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySection {
    pub file: PathBuf,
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
    #[error("phases.order must not be empty")]
    EmptyPhaseOrder,
    #[error("phases.order contains a blank phase name")]
    BlankPhaseName,
    #[error("phases.order lists `{name}` more than once")]
    DuplicatePhase { name: String },
    #[error("phases.current `{name}` is not listed in phases.order")]
    CurrentPhaseNotInOrder { name: String },
    #[error("[phases] is required in format 2")]
    MissingPhases,
    #[error(
        "[phases] is not read in format 3: declare `phases` and `current` in the policy that \
         [policy] names, and remove [phases]"
    )]
    PhasesInFormat3,
    #[error(
        "[policy] is read in format 3 only: write `format = 3` under [project] to use a policy"
    )]
    PolicyBeforeFormat3,
}

/// Parses and validates the text of an `inka.toml` file.
///
/// # Errors
///
/// Returns a [`ManifestError`] when the TOML is malformed, contains unknown
/// keys, names a `project.format` inka does not know, has an empty or blank
/// `project.name`, names a `project.inka-version` that is not written as a
/// version, has an empty `phases.order` or
/// a blank phase name in it, repeats a phase in `phases.order`, or names a
/// `phases.current` that `phases.order` does not contain; or, in format 2,
/// lacks `[phases]` or has `[policy]`, and, in format 3, has `[phases]`.
///
/// In format 3 the phases are those of the policy, which the manifest does
/// not read: they are empty here until the loader reads the policy.
pub fn parse_manifest(text: &str) -> Result<Manifest, ManifestError> {
    let mut manifest: Manifest = toml::from_str(text)?;
    validate(&manifest)?;
    if let Some(phases) = manifest.declared_phases.take() {
        manifest.phases = phases;
    }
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

    let phases = match (manifest.project.format, &manifest.declared_phases) {
        (Format::V2, Some(phases)) => phases,
        (Format::V2, None) => return Err(ManifestError::MissingPhases),
        (Format::V3, Some(_)) => return Err(ManifestError::PhasesInFormat3),
        (Format::V3, None) => return Ok(()),
    };
    if manifest.project.format == Format::V2 && manifest.policy.is_some() {
        return Err(ManifestError::PolicyBeforeFormat3);
    }
    if phases.order.is_empty() {
        return Err(ManifestError::EmptyPhaseOrder);
    }

    let mut seen = HashSet::new();
    for name in &phases.order {
        if name.trim().is_empty() {
            return Err(ManifestError::BlankPhaseName);
        }
        if !seen.insert(name.as_str()) {
            return Err(ManifestError::DuplicatePhase { name: name.clone() });
        }
    }

    if !phases.order.contains(&phases.current) {
        return Err(ManifestError::CurrentPhaseNotInOrder {
            name: phases.current.clone(),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a manifest from per-section body lines; `None` omits the section.
    fn manifest_text(project: Option<&str>, phases: Option<&str>, values: Option<&str>) -> String {
        let sections = [
            project.map(|body| format!("[project]\n{body}\n")),
            phases.map(|body| format!("[phases]\n{body}\n")),
            values.map(|body| format!("[values]\n{body}\n")),
        ];
        sections.into_iter().flatten().collect()
    }

    const PROJECT: &str = "name = \"demo\"";
    const PHASES: &str = "order = [\"M0\", \"M1\"]\ncurrent = \"M0\"";
    const VALUES: &str = "files = [\"values.toml\", \"extra.toml\"]";

    #[test]
    fn parses_manifest_with_all_sections() {
        // Arrange
        let text = manifest_text(Some(PROJECT), Some(PHASES), Some(VALUES));

        // Act
        let manifest = parse_manifest(&text).expect("full manifest should parse");

        // Assert
        assert_eq!(manifest.project.name, "demo");
        assert_eq!(manifest.phases.order, ["M0", "M1"]);
        assert_eq!(manifest.phases.current, "M0");
        assert_eq!(
            manifest.values.files,
            [PathBuf::from("values.toml"), PathBuf::from("extra.toml")]
        );
    }

    #[test]
    fn format_is_2_when_the_manifest_does_not_say() {
        // Arrange
        let text = manifest_text(Some(PROJECT), Some(PHASES), Some(VALUES));

        // Act
        let manifest = parse_manifest(&text).expect("manifest should parse");

        // Assert
        assert_eq!(manifest.project.format, Format::V2);
    }

    #[test]
    fn reads_format_2() {
        // Arrange
        let project = format!("{PROJECT}\nformat = 2");
        let text = manifest_text(Some(&project), Some(PHASES), Some(VALUES));

        // Act
        let manifest = parse_manifest(&text).expect("format 2 should parse");

        // Assert
        assert_eq!(manifest.project.format, Format::V2);
    }

    #[test]
    fn format_1_is_refused_with_how_to_move() {
        // Arrange
        let project = format!("{PROJECT}\nformat = 1");
        let text = manifest_text(Some(&project), Some(PHASES), Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("format 1 should be refused");

        // Assert: one message, which says what to do.
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains(FORMAT_1_MOVED), "{error}");
        // In an order that can be followed: `inka review` reads the manifest,
        // so the manifest is changed before the records are made again.
        let step = |words: &str| {
            FORMAT_1_MOVED
                .find(words)
                .unwrap_or_else(|| panic!("the message names `{words}`"))
        };
        assert!(step("write `format = 2`") < step("`supporters:`"));
        assert!(step("`supporters:`") < step("`inka review`"));
    }

    #[test]
    fn rejects_unknown_format_naming_the_value() {
        for value in ["0", "4", "-1"] {
            // Arrange
            let project = format!("{PROJECT}\nformat = {value}");
            let text = manifest_text(Some(&project), Some(PHASES), Some(VALUES));

            // Act
            let error = parse_manifest(&text).expect_err("unknown format should be rejected");

            // Assert
            assert!(matches!(error, ManifestError::Toml(_)));
            let message = error.to_string();
            assert!(message.contains(&format!("unknown project format {value}")));
            assert!(message.contains("this inka knows formats 2 and 3"));
        }
    }

    #[test]
    fn rejects_format_that_is_not_an_integer() {
        // Arrange
        let project = format!("{PROJECT}\nformat = \"2\"");
        let text = manifest_text(Some(&project), Some(PHASES), Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("string format should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
    }

    #[test]
    fn inka_version_is_absent_when_the_manifest_does_not_say() {
        // Arrange
        let text = manifest_text(Some(PROJECT), Some(PHASES), Some(VALUES));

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
            let text = manifest_text(Some(&project), Some(PHASES), Some(VALUES));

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
            let text = manifest_text(Some(&project), Some(PHASES), Some(VALUES));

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
        let text = manifest_text(Some(&project), Some(PHASES), Some(VALUES));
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
        // Arrange: an empty phase order, a key this inka does not know, and a
        // missing section, each beside a version that is not the running one.
        let version = "inka-version = \"1.2.3\"";
        let texts = [
            manifest_text(
                Some(&format!("{PROJECT}\n{version}")),
                Some("order = []\ncurrent = \"M0\""),
                Some(VALUES),
            ),
            manifest_text(
                Some(&format!("{PROJECT}\n{version}\nnew-key = true")),
                Some(PHASES),
                Some(VALUES),
            ),
            manifest_text(Some(&format!("{PROJECT}\n{version}")), None, None),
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
        let text = manifest_text(None, Some(PHASES), Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("missing [project] should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("project"));
    }

    #[test]
    fn rejects_missing_phases_section() {
        // Arrange
        let text = manifest_text(Some(PROJECT), None, Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("missing [phases] should be rejected");

        // Assert: format 2, the default, needs it.
        assert_eq!(error, ManifestError::MissingPhases);
        assert!(error.to_string().contains("[phases]"));
    }

    #[test]
    fn format_3_reads_no_phases_from_the_manifest_and_names_its_policy() {
        // Arrange
        let project = format!("{PROJECT}\nformat = 3");
        let text = format!(
            "{}\n[policy]\nfile = \"project.inkapolicy\"\n",
            manifest_text(Some(&project), None, Some(VALUES))
        );

        // Act
        let manifest = parse_manifest(&text).expect("format 3 without [phases] parses");

        // Assert: no phases until the loader reads the policy.
        assert_eq!(manifest.project.format, Format::V3);
        assert!(manifest.phases.is_empty());
        assert_eq!(
            manifest.policy.map(|policy| policy.file),
            Some(PathBuf::from("project.inkapolicy"))
        );
    }

    #[test]
    fn format_3_without_a_policy_parses() {
        let project = format!("{PROJECT}\nformat = 3");
        let manifest = parse_manifest(&manifest_text(Some(&project), None, Some(VALUES)))
            .expect("a policy is optional");
        assert!(manifest.policy.is_none());
        assert!(manifest.phases.is_empty());
    }

    #[test]
    fn format_3_refuses_phases_in_the_manifest() {
        let project = format!("{PROJECT}\nformat = 3");
        let error = parse_manifest(&manifest_text(Some(&project), Some(PHASES), Some(VALUES)))
            .expect_err("[phases] is the policy's in format 3");
        assert_eq!(error, ManifestError::PhasesInFormat3);
        assert!(error.to_string().contains("in the policy"));
    }

    #[test]
    fn format_2_refuses_a_policy() {
        let text = format!(
            "{}\n[policy]\nfile = \"project.inkapolicy\"\n",
            manifest_text(Some(PROJECT), Some(PHASES), Some(VALUES))
        );
        let error = parse_manifest(&text).expect_err("a policy needs format 3");
        assert_eq!(error, ManifestError::PolicyBeforeFormat3);
        assert!(error.to_string().contains("format = 3"));
    }

    #[test]
    fn rejects_missing_values_section() {
        // Arrange
        let text = manifest_text(Some(PROJECT), Some(PHASES), None);

        // Act
        let error = parse_manifest(&text).expect_err("missing [values] should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("values"));
    }

    #[test]
    fn rejects_unknown_top_level_key() {
        // Arrange
        let text = format!(
            "{}\n[extras]\nlocation = \"x\"\n",
            manifest_text(Some(PROJECT), Some(PHASES), Some(VALUES))
        );

        // Act
        let error = parse_manifest(&text).expect_err("unknown section should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("extras"));
    }

    #[test]
    fn rejects_unknown_key_inside_project_section() {
        // Arrange
        let text = manifest_text(
            Some("name = \"demo\"\nowner = \"x\""),
            Some(PHASES),
            Some(VALUES),
        );

        // Act
        let error = parse_manifest(&text).expect_err("typoed key should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("owner"));
    }

    #[test]
    fn rejects_unknown_key_inside_phases_section() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            Some("order = [\"M0\"]\ncurrent = \"M0\"\nnext = \"M1\""),
            Some(VALUES),
        );

        // Act
        let error = parse_manifest(&text).expect_err("typoed key should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("next"));
    }

    #[test]
    fn rejects_unknown_key_inside_values_section() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            Some(PHASES),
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
        let text = manifest_text(Some("name = \"  \""), Some(PHASES), Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("blank project.name should be rejected");

        // Assert
        assert_eq!(error, ManifestError::EmptyProjectName);
    }

    #[test]
    fn rejects_empty_phase_order() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            Some("order = []\ncurrent = \"M0\""),
            Some(VALUES),
        );

        // Act
        let error = parse_manifest(&text).expect_err("empty phases.order should be rejected");

        // Assert
        assert_eq!(error, ManifestError::EmptyPhaseOrder);
    }

    #[test]
    fn rejects_blank_phase_name_in_order() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            Some("order = [\"M0\", \" \"]\ncurrent = \"M0\""),
            Some(VALUES),
        );

        // Act
        let error = parse_manifest(&text).expect_err("blank phase name should be rejected");

        // Assert
        assert_eq!(error, ManifestError::BlankPhaseName);
    }

    #[test]
    fn rejects_current_phase_that_is_not_in_order() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            Some("order = [\"M0\", \"M1\"]\ncurrent = \"M2\""),
            Some(VALUES),
        );

        // Act
        let error = parse_manifest(&text).expect_err("current outside order should be rejected");

        // Assert
        assert_eq!(
            error,
            ManifestError::CurrentPhaseNotInOrder {
                name: "M2".to_string()
            }
        );
    }

    #[test]
    fn rejects_duplicate_phase_in_order() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            Some("order = [\"M0\", \"M1\", \"M0\"]\ncurrent = \"M1\""),
            Some(VALUES),
        );

        // Act
        let error = parse_manifest(&text).expect_err("duplicate phase should be rejected");

        // Assert
        assert_eq!(
            error,
            ManifestError::DuplicatePhase {
                name: "M0".to_string()
            }
        );
    }

    #[test]
    fn phase_index_maps_names_to_ordinals() {
        // Arrange
        let text = manifest_text(Some(PROJECT), Some(PHASES), Some(VALUES));
        let manifest = parse_manifest(&text).expect("manifest should parse");

        // Act
        let index = manifest.phases.phase_index();

        // Assert
        assert_eq!(index.get("M0"), Some(&0));
        assert_eq!(index.get("M1"), Some(&1));
        assert_eq!(index.get("M2"), None);
    }
}

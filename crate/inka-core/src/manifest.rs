//! `inka.toml` project manifest: loading configuration, deserialized from
//! TOML.
//!
//! Unknown keys are rejected (`deny_unknown_fields`) so a typo fails loudly
//! instead of being silently ignored. Which files form the argument is not
//! configuration — `argument/` is read by convention — so the manifest stays
//! small: the policy file, which declares the phases, and where to find
//! values files.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::Deserialize;

/// The parsed contents of an `inka.toml` file.
///
/// `[project]` and `[values]` are required. `[phases]` is an error that says
/// how to move the project ([`PHASES_MOVED`]): the phases are declared in the
/// policy that `[policy]` names (`docs/en/design/policy-language.md`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub project: ProjectSection,
    /// The phases of the project: the `phases` and `current` of the policy,
    /// which the loader puts here, and none when the project has no policy
    /// or its policy declares none.
    #[serde(skip)]
    pub phases: PhasesSection,
    /// Whether the text has `[phases]`, whatever is in it: no project has
    /// the section any more.
    #[serde(rename = "phases", default, deserialize_with = "present")]
    phases_written: bool,
    /// The policy of the project, when it has one.
    #[serde(default)]
    pub policy: Option<PolicySection>,
    pub values: ValuesSection,
    /// Absent when the project imports no test evidence.
    #[serde(default)]
    pub evidence: Option<EvidenceSection>,
}

/// Reads a value whatever it is, and says that it was there.
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    serde::de::IgnoredAny::deserialize(deserializer).map(|_| true)
}

/// The `[project]` section. `name` is only used for display today.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSection {
    pub name: String,
    /// How the hashes and records of the state are laid out: format 3 in
    /// the working tree, whose manifest does not say it — one that names a
    /// format, 3 included, is refused ([`refused_format`]) — and the format
    /// of its time in the manifest of a commit ([`parse_committed`]).
    #[serde(default, deserialize_with = "refused_format")]
    pub format: Format,
    /// The version of inka the project uses, when it names one. An inka of
    /// another version computes nothing for the project: see
    /// [`require_running_version`]. A project that names none is
    /// computed by whichever inka reads it.
    #[serde(default, rename = "inka-version")]
    pub inka_version: Option<String>,
}

/// The layout of the hashes and records of a state of a project: what the
/// check against the history asks of the manifest of a commit
/// ([`parse_committed`]), and nothing else in inka branches on.
///
/// Format 3 is the only format a project is read as: the policy
/// (`docs/en/design/policy-language.md`), the hash v3, which holds the tags
/// of a node, and the record v3, which can be on a part of the policy.
/// `inka.toml` does not name it: the key `project.format` is refused,
/// with how to move the project when it names format 1 or 2
/// ([`FORMAT_1_MOVED`], [`FORMAT_2_MOVED`]) and with what to remove when it
/// names format 3 ([`FORMAT_3_NAMED`]). Format 2, the hash v2 and the
/// record v2, is what a commit made before the move is of; neither is
/// computed or read any more. The format is not the version of inka — it
/// says how records and hashes are laid out, not which release computes
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    /// The hash v2 and the record v2: a commit made before the project
    /// moved. No project is read as it.
    V2,
    /// The policy, the hash v3 and the record v3.
    #[default]
    V3,
}

/// The page that says how to move a project to format 3.
macro_rules! migrating_to_format_3 {
    () => {
        "https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/"
    };
}

/// The page that says how to move a project to format 3, which every error
/// about what format 3 does not read ends with.
pub const MIGRATING_TO_FORMAT_3: &str = migrating_to_format_3!();

/// What a project that names format 3 is told: the key is not written.
pub const FORMAT_3_NAMED: &str = concat!(
    "`format = 3` is not written: format 3 is the only format, so remove the line `format` from \
     [project] in inka.toml; see ",
    migrating_to_format_3!()
);

/// What a project that names format 2 is told: how to move to format 3.
pub const FORMAT_2_MOVED: &str = concat!(
    "format 2 is no longer read: remove the line `format` from [project] in inka.toml, move \
     [phases] to a policy file, remove the old records under `records/`, and review the argument \
     again with `inka review`; see ",
    migrating_to_format_3!()
);

/// What a project that names format 1 is told: how to move to format 3.
pub const FORMAT_1_MOVED: &str = concat!(
    "format 1 is no longer read: write `supporters:` where the argument says `children:` (see \
     https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-2/), remove the line `format` \
     from [project] in inka.toml, move [phases] to a policy file, remove the old records under \
     `approvals/` and `records/`, and review the argument again with `inka review`; see ",
    migrating_to_format_3!()
);

/// What a project whose `inka.toml` has `[phases]` is told: where the phases
/// are declared now.
pub const PHASES_MOVED: &str = concat!(
    "[phases] is no longer read in inka.toml: write `phases { ... }` and `current ...` in a \
     policy file, name the file under `[policy]` as `file = \"...\"`, remove [phases], and accept \
     the parts of the policy with `inka review --policy`: a policy is not formal until its parts \
     are accepted, and the argument is not established while its policy is not formal; see ",
    migrating_to_format_3!()
);

/// What a store that holds a record v2 is told: format 3 reads none.
pub const RECORD_V2_MOVED: &str = concat!(
    "a record v2 is not read: format 3 reads no record v2, so remove the old records and stored \
     views under `records/` and review the argument again with `inka review`; see ",
    migrating_to_format_3!()
);

/// What `check` says of a stored view of the hash v2, which only a record
/// v2 names.
pub const VIEW_V2_MOVED: &str = concat!(
    "is a stored view of format 2, which only a record v2 names: remove it with the old records \
     under `records/`; see ",
    migrating_to_format_3!()
);

/// Refuses `project.format`, whatever it names: with how to move the project
/// for format 1 and format 2, and with what to remove for format 3.
fn refused_format<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Format, D::Error> {
    let named = i64::deserialize(deserializer)?;
    Err(serde::de::Error::custom(match named {
        1 => FORMAT_1_MOVED.to_owned(),
        2 => FORMAT_2_MOVED.to_owned(),
        3 => FORMAT_3_NAMED.to_owned(),
        other => format!(
            "unknown project format {other}: format 3 is the only format, and inka.toml does not \
             name it"
        ),
    }))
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

/// The `[policy]` section: the policy file, relative to the manifest's
/// directory.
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
    /// `[phases]` in `inka.toml`, where no project declares its phases.
    #[error("{PHASES_MOVED}")]
    PhasesMoved,
    /// A commit of format 2 without `[phases]`: see [`parse_committed`].
    #[error("[phases] is required in format 2")]
    MissingPhases,
    /// A commit of format 2 with `[policy]`: see [`parse_committed`].
    #[error("[policy] is not read in format 2")]
    PolicyBeforeFormat3,
    /// A commit that names a format no inka since format 2 reads: see
    /// [`parse_committed`].
    #[error("unknown project format {value}")]
    UnknownFormat { value: String },
}

/// Parses and validates the text of an `inka.toml` file.
///
/// # Errors
///
/// Returns a [`ManifestError`] when the TOML is malformed, contains unknown
/// keys, names a `project.format`, has an empty or blank `project.name`,
/// names a `project.inka-version` that is not written as a version, or has
/// `[phases]`.
///
/// The phases are those of the policy, which the manifest does not read:
/// they are empty here until the loader reads the policy.
pub fn parse_manifest(text: &str) -> Result<Manifest, ManifestError> {
    let manifest: Manifest = toml::from_str(text)?;
    validate(&manifest)?;
    if manifest.phases_written {
        return Err(ManifestError::PhasesMoved);
    }
    Ok(manifest)
}

/// Parses the text of the `inka.toml` a commit holds, which may have been
/// written before the project moved to format 3: what the check against
/// the history reads a past state with ([`crate::history`]).
///
/// The format of the state is the one its text names, 2 or 3. A text that
/// names none is of format 2 when it has `[phases]`, as every project of
/// format 2 had, and of format 3 when it has not. A state of format 2 has
/// its `[phases]` and no `[policy]`; one of format 3 has no `[phases]`.
///
/// # Errors
///
/// Returns a [`ManifestError`] when the text is not a manifest of format 2
/// or of format 3 as the inka of its time read it: what [`parse_manifest`]
/// refuses apart from the format and `[phases]`, a format other than 2 and
/// 3, `[phases]` that is missing, empty, or names a blank phase, a phase
/// twice or a current phase outside the order in format 2, `[policy]` in
/// format 2, and `[phases]` beside `format = 3`.
pub fn parse_committed(text: &str) -> Result<Manifest, ManifestError> {
    let mut table: toml::Table = toml::from_str(text)?;
    let named = table
        .get_mut("project")
        .and_then(toml::Value::as_table_mut)
        .and_then(|project| project.remove("format"));
    let phases = table.remove("phases");
    // The format named, or the one `[phases]` says where none is named.
    let format = match named.as_ref().map(toml::Value::as_integer) {
        None => {
            if phases.is_some() {
                Format::V2
            } else {
                Format::V3
            }
        }
        Some(Some(2)) => Format::V2,
        Some(Some(3)) => Format::V3,
        Some(_) => {
            return Err(ManifestError::UnknownFormat {
                value: named.map(|value| value.to_string()).unwrap_or_default(),
            });
        }
    };
    let mut manifest: Manifest = table.try_into()?;
    validate(&manifest)?;
    match (format, phases) {
        (Format::V2, None) => return Err(ManifestError::MissingPhases),
        (Format::V3, Some(_)) => return Err(ManifestError::PhasesMoved),
        (Format::V3, None) => {}
        (Format::V2, Some(phases)) => {
            if manifest.policy.is_some() {
                return Err(ManifestError::PolicyBeforeFormat3);
            }
            let phases: PhasesSection = phases.try_into()?;
            validate_phases(&phases)?;
            manifest.phases = phases;
        }
    }
    manifest.project.format = format;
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

/// Holds the `[phases]` of a commit of format 2 to what format 2 asked of it.
fn validate_phases(phases: &PhasesSection) -> Result<(), ManifestError> {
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
        let text = format!(
            "{}\n[policy]\nfile = \"project.inkapolicy\"\n",
            manifest_text(Some(PROJECT), None, Some(VALUES))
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
    fn format_is_3_and_the_manifest_does_not_say() {
        // Arrange
        let text = manifest_text(Some(PROJECT), None, Some(VALUES));

        // Act
        let manifest = parse_manifest(&text).expect("manifest should parse");

        // Assert
        assert_eq!(manifest.project.format, Format::V3);
        assert_eq!(Format::default(), Format::V3);
    }

    #[test]
    fn a_policy_is_optional() {
        let manifest = parse_manifest(&manifest_text(Some(PROJECT), None, Some(VALUES)))
            .expect("a policy is optional");
        assert!(manifest.policy.is_none());
        assert!(manifest.phases.is_empty());
    }

    /// The error of a manifest that names the format `value`.
    fn naming_format(value: &str) -> String {
        let project = format!("{PROJECT}\nformat = {value}");
        let error = parse_manifest(&manifest_text(Some(&project), None, Some(VALUES)))
            .expect_err("a named format should be refused");
        assert!(matches!(error, ManifestError::Toml(_)));
        error.to_string()
    }

    #[test]
    fn format_3_is_refused_with_the_line_to_remove() {
        let message = naming_format("3");
        assert!(message.contains(FORMAT_3_NAMED), "{message}");
        assert!(FORMAT_3_NAMED.contains("format 3 is the only format"));
        assert!(FORMAT_3_NAMED.contains("remove the line `format`"));
    }

    #[test]
    fn format_2_is_refused_with_how_to_move() {
        // Act
        let message = naming_format("2");

        // Assert: one message, which says what to do.
        assert!(message.contains(FORMAT_2_MOVED), "{message}");
        // In an order that can be followed: `inka review` reads the manifest
        // and the store, so the manifest is changed and the old records are
        // removed before the argument is reviewed again.
        let step = |words: &str| {
            FORMAT_2_MOVED
                .find(words)
                .unwrap_or_else(|| panic!("the message names `{words}`"))
        };
        assert!(step("remove the line `format`") < step("[phases]"));
        assert!(step("[phases]") < step("remove the old records"));
        assert!(step("remove the old records") < step("`inka review`"));
    }

    #[test]
    fn format_1_is_refused_with_how_to_move() {
        // Act
        let message = naming_format("1");

        // Assert: the step format 2 asked for first, then those of format 3.
        assert!(message.contains(FORMAT_1_MOVED), "{message}");
        let step = |words: &str| {
            FORMAT_1_MOVED
                .find(words)
                .unwrap_or_else(|| panic!("the message names `{words}`"))
        };
        assert!(step("`supporters:`") < step("remove the line `format`"));
        assert!(step("migrating-to-format-2/") < step("migrating-to-format-3/"));
        assert!(step("remove the old records") < step("`inka review`"));
    }

    #[test]
    fn every_error_about_the_move_ends_with_the_guide() {
        for message in [
            FORMAT_1_MOVED,
            FORMAT_2_MOVED,
            FORMAT_3_NAMED,
            PHASES_MOVED,
            RECORD_V2_MOVED,
            VIEW_V2_MOVED,
        ] {
            assert!(message.ends_with(MIGRATING_TO_FORMAT_3), "{message}");
        }
    }

    #[test]
    fn rejects_unknown_format_naming_the_value() {
        for value in ["0", "4", "-1"] {
            // Act
            let message = naming_format(value);

            // Assert
            assert!(message.contains(&format!("unknown project format {value}")));
            assert!(message.contains("format 3 is the only format"));
        }
    }

    #[test]
    fn phases_in_the_manifest_are_refused_with_how_to_move() {
        // Whatever the section holds: it is not read.
        for phases in [PHASES, "order = []", "anything = 1"] {
            // Act
            let error = parse_manifest(&manifest_text(Some(PROJECT), Some(phases), Some(VALUES)))
                .expect_err("[phases] is the policy's");

            // Assert
            assert_eq!(error, ManifestError::PhasesMoved);
            assert_eq!(error.to_string(), PHASES_MOVED);
        }
        for words in [
            "`phases { ... }` and `current ...`",
            "`[policy]`",
            "`inka review --policy`",
            "not formal until its parts are accepted",
        ] {
            assert!(PHASES_MOVED.contains(words), "{words}");
        }
    }

    #[test]
    fn rejects_format_that_is_not_an_integer() {
        // Arrange
        let project = format!("{PROJECT}\nformat = \"3\"");
        let text = manifest_text(Some(&project), None, Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("string format should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
    }

    #[test]
    fn inka_version_is_absent_when_the_manifest_does_not_say() {
        // Arrange
        let text = manifest_text(Some(PROJECT), None, Some(VALUES));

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
            let text = manifest_text(Some(&project), None, Some(VALUES));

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
            let text = manifest_text(Some(&project), None, Some(VALUES));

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
        let text = manifest_text(Some(&project), None, Some(VALUES));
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
        // Arrange: `[phases]`, a named format, a key this inka does not know,
        // and a missing section, each beside a version that is not the
        // running one.
        let version = "inka-version = \"1.2.3\"";
        let texts = [
            manifest_text(
                Some(&format!("{PROJECT}\n{version}")),
                Some("order = []\ncurrent = \"M0\""),
                Some(VALUES),
            ),
            manifest_text(
                Some(&format!("{PROJECT}\n{version}\nformat = 2")),
                None,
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
        let text = manifest_text(None, None, Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("missing [project] should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("project"));
    }

    #[test]
    fn rejects_missing_values_section() {
        // Arrange
        let text = manifest_text(Some(PROJECT), None, None);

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
            manifest_text(Some(PROJECT), None, Some(VALUES))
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
        let text = manifest_text(Some("name = \"demo\"\nowner = \"x\""), None, Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("typoed key should be rejected");

        // Assert
        assert!(matches!(error, ManifestError::Toml(_)));
        assert!(error.to_string().contains("owner"));
    }

    #[test]
    fn rejects_unknown_key_inside_values_section() {
        // Arrange
        let text = manifest_text(
            Some(PROJECT),
            None,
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
        let text = manifest_text(Some("name = \"  \""), None, Some(VALUES));

        // Act
        let error = parse_manifest(&text).expect_err("blank project.name should be rejected");

        // Assert
        assert_eq!(error, ManifestError::EmptyProjectName);
    }

    #[test]
    fn a_commit_of_format_2_is_read_with_its_phases() {
        // Named, and not named: every project of format 2 had `[phases]`.
        for project in [format!("{PROJECT}\nformat = 2"), PROJECT.to_owned()] {
            // Act
            let manifest =
                parse_committed(&manifest_text(Some(&project), Some(PHASES), Some(VALUES)))
                    .expect("a manifest of format 2 reads");

            // Assert
            assert_eq!(manifest.project.format, Format::V2);
            assert_eq!(manifest.phases.order, ["M0", "M1"]);
            assert_eq!(manifest.phases.current, "M0");
        }
    }

    #[test]
    fn a_commit_of_format_3_is_read_whether_it_names_the_format() {
        for project in [format!("{PROJECT}\nformat = 3"), PROJECT.to_owned()] {
            // Arrange
            let text = format!(
                "{}\n[policy]\nfile = \"project.inkapolicy\"\n",
                manifest_text(Some(&project), None, Some(VALUES))
            );

            // Act
            let manifest = parse_committed(&text).expect("a manifest of format 3 reads");

            // Assert
            assert_eq!(manifest.project.format, Format::V3);
            assert!(manifest.phases.is_empty());
            assert_eq!(
                manifest.policy.map(|policy| policy.file),
                Some(PathBuf::from("project.inkapolicy"))
            );
        }
    }

    #[test]
    fn a_commit_is_held_to_what_its_format_asked() {
        let committed = |project: &str, phases: Option<&str>, more: &str| {
            parse_committed(&format!(
                "{}{more}",
                manifest_text(Some(project), phases, Some(VALUES))
            ))
        };
        let of_2 = format!("{PROJECT}\nformat = 2");
        let of_3 = format!("{PROJECT}\nformat = 3");
        let policy = "\n[policy]\nfile = \"project.inkapolicy\"\n";
        let phases = |body: &'static str| Some(body);

        assert_eq!(
            committed(&of_2, None, ""),
            Err(ManifestError::MissingPhases)
        );
        assert_eq!(
            committed(&of_2, Some(PHASES), policy),
            Err(ManifestError::PolicyBeforeFormat3)
        );
        assert_eq!(
            committed(PROJECT, Some(PHASES), policy),
            Err(ManifestError::PolicyBeforeFormat3)
        );
        assert_eq!(
            committed(&of_3, Some(PHASES), ""),
            Err(ManifestError::PhasesMoved)
        );
        assert_eq!(
            committed(PROJECT, phases("order = []\ncurrent = \"M0\""), ""),
            Err(ManifestError::EmptyPhaseOrder)
        );
        assert_eq!(
            committed(
                PROJECT,
                phases("order = [\"M0\", \" \"]\ncurrent = \"M0\""),
                ""
            ),
            Err(ManifestError::BlankPhaseName)
        );
        assert_eq!(
            committed(
                PROJECT,
                phases("order = [\"M0\", \"M1\"]\ncurrent = \"M2\""),
                ""
            ),
            Err(ManifestError::CurrentPhaseNotInOrder {
                name: "M2".to_string()
            })
        );
        assert_eq!(
            committed(
                PROJECT,
                phases("order = [\"M0\", \"M1\", \"M0\"]\ncurrent = \"M1\""),
                ""
            ),
            Err(ManifestError::DuplicatePhase {
                name: "M0".to_string()
            })
        );
        // A key `[phases]` never had, a format no inka since format 2
        // reads, and what `parse_manifest` refuses of any manifest.
        assert!(matches!(
            committed(
                PROJECT,
                phases("order = [\"M0\"]\ncurrent = \"M0\"\nnext = \"M1\""),
                ""
            ),
            Err(ManifestError::Toml(_))
        ));
        for value in ["1", "4", "\"2\""] {
            let project = format!("{PROJECT}\nformat = {value}");
            assert_eq!(
                committed(&project, Some(PHASES), ""),
                Err(ManifestError::UnknownFormat {
                    value: value.to_owned()
                })
            );
        }
        assert_eq!(
            committed("name = \" \"", None, ""),
            Err(ManifestError::EmptyProjectName)
        );
        assert!(matches!(
            committed(PROJECT, None, "\n[extras]\nlocation = \"x\"\n"),
            Err(ManifestError::Toml(_))
        ));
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

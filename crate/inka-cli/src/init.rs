//! The `inka init` command: lay out a new project — a manifest, a values file,
//! and a starter argument — that `inka check` and `inka fmt --check` accept as
//! it stands. With `--phases` it has a policy file too, which declares the
//! phases and is to be accepted before the argument can be established.
//!
//! It also writes the one git rule inka needs: a `.gitattributes` that keeps
//! git from converting the line endings of the records, which are compared
//! with the git history byte for byte. A `.gitattributes` that is already
//! there is left as it is, and the lines to add to it are said.
//!
//! Initialisation only ever adds files. Every file it would write is checked
//! up front, and each is then created with `create_new`, so an existing
//! project, or a file that appears between the check and the write, is never
//! overwritten.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use inka_core::manifest::{RUNNING_VERSION, parse_manifest};
use inka_core::source::{Diagnostics, Error, SourceMap, Warning};

use crate::check::Outcome;
use crate::render::render;

/// The manifest's file name, read by every other command.
const MANIFEST: &str = "inka.toml";
/// The values file the manifest lists.
const VALUES: &str = "values.toml";
/// The policy file the manifest names, when the project has phases.
const POLICY: &str = "project.inkapolicy";
/// The directory the argument is read from by convention.
const ARGUMENT_DIR: &str = "argument";
/// The starter argument file, inside [`ARGUMENT_DIR`].
const STARTER: &str = "objective.inka";
/// The file of git attributes, in the project directory: its patterns are
/// read from there, wherever the project is in its repository.
const ATTRIBUTES: &str = ".gitattributes";

/// What `inka init` was asked to create.
#[derive(Debug, Clone)]
pub struct Options {
    /// `project.name`; defaults to the project directory's name.
    pub name: Option<String>,
    /// The phases in their order, which a policy file declares with the
    /// first as the current one; empty for a project without phases, which
    /// has no policy.
    pub phases: Vec<String>,
}

/// Runs `inka init` in `project_dir`, creating the directory if it is missing.
///
/// Every created path is listed on `out`. When a policy file is among them,
/// `err` is told that the policy is to be accepted. The run fails, writing
/// nothing, when the directory already holds a manifest or any other file
/// init would write, when no name is given and none can be derived from the
/// directory, or when the name is not one a manifest accepts or the phases
/// are not ones a policy declares.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out` or `err`. A failure to
/// create a file is reported on `err` instead.
pub fn run(
    project_dir: &Path,
    options: &Options,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    match scaffold(project_dir, options) {
        Ok((created, attributes_left)) => {
            for path in &created {
                writeln!(out, "{}", path.display())?;
            }
            if let Some(existing) = attributes_left {
                let diagnostics = Diagnostics {
                    errors: Vec::new(),
                    warnings: vec![Warning::unanchored(format!(
                        "{} already exists and is left as it is; add `{RECORDS_ATTRIBUTE}`, \
                         `{VIEWS_ATTRIBUTE}` and `{POLICIES_ATTRIBUTE}` to it, so that git does \
                         not convert the line endings of the records",
                        existing.display()
                    ))],
                };
                render(&SourceMap::new(), &diagnostics, err, color)?;
            }
            if let Some(policy) = created.iter().find(|path| path.ends_with(POLICY)) {
                writeln!(
                    err,
                    "note: {} declares the phases, and no one has accepted it yet: accept its \
                     parts with `inka review --policy --as <reviewer>`, since the argument is \
                     not established while its policy is not formal",
                    policy.display()
                )?;
            }
            Ok(Outcome::Ok)
        }
        Err(message) => {
            let diagnostics = Diagnostics {
                errors: vec![Error::unanchored(message)],
                warnings: Vec::new(),
            };
            render(&SourceMap::new(), &diagnostics, err, color)?;
            Ok(Outcome::Failed)
        }
    }
}

/// Validates the request, then writes the project. Returns the created paths
/// in creation order, with the `.gitattributes` that was there already and
/// lacks the lines of the records, if there is one; or the one message
/// explaining why nothing was written.
fn scaffold(
    project_dir: &Path,
    options: &Options,
) -> Result<(Vec<PathBuf>, Option<PathBuf>), String> {
    if let Some(phase) = options.phases.iter().find(|phase| !is_identifier(phase)) {
        return Err(format!(
            "phase `{phase}` is not an identifier ([A-Za-z_][A-Za-z0-9_-]*), so `until:` could not name it"
        ));
    }
    let name = match &options.name {
        Some(name) => name.clone(),
        None => derive_name(project_dir)?,
    };
    let policy = (!options.phases.is_empty())
        .then(|| policy_text(&options.phases))
        .transpose()?;
    let manifest = manifest_text(&name, policy.is_some());
    // The manifest is generated, so a rejection here is a bad name, reported
    // in the words `inka check` would use.
    parse_manifest(&manifest).map_err(|error| error.to_string())?;

    let argument_dir = project_dir.join(ARGUMENT_DIR);
    let mut files = vec![
        (project_dir.join(MANIFEST), manifest),
        (project_dir.join(VALUES), VALUES_TEXT.to_owned()),
    ];
    if let Some(policy) = policy {
        files.push((project_dir.join(POLICY), policy));
    }
    files.push((argument_dir.join(STARTER), STARTER_TEXT.to_owned()));
    if let Some((existing, _)) = files.iter().find(|(path, _)| path.exists()) {
        return Err(format!(
            "{} already exists; `inka init` never overwrites a file",
            existing.display()
        ));
    }

    // The attributes are the one file that may be there already: a project
    // at the top of a repository shares the repository's. It is not
    // overwritten, and not a reason to refuse.
    let attributes = project_dir.join(ATTRIBUTES);
    // The entry itself is looked at, and not what it leads to: a link to
    // a file that is not there is an entry too, and is left as it is.
    let attributes_left = match fs::symlink_metadata(&attributes) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            files.push((attributes, attributes_text()));
            None
        }
        // There, of whatever kind: said, unless it is text that has the
        // three lines already: those of the records, of the stored views and
        // of the stored versions of the policy, which the project keeps from
        // the day it has a policy.
        _ => {
            let has_all = fs::read_to_string(&attributes).is_ok_and(|text| {
                let has = |rule: &str| text.lines().any(|line| line.trim() == rule);
                has(RECORDS_ATTRIBUTE) && has(VIEWS_ATTRIBUTE) && has(POLICIES_ATTRIBUTE)
            });
            (!has_all).then_some(attributes)
        }
    };

    let mut created = Vec::new();
    for dir in [project_dir, argument_dir.as_path()] {
        if !dir.exists() {
            fs::create_dir_all(dir)
                .map_err(|error| format!("failed to create {}: {error}", dir.display()))?;
            created.push(dir.to_path_buf());
        }
    }
    for (path, text) in files {
        create_new(&path, &text)
            .map_err(|error| format!("failed to create {}: {error}", path.display()))?;
        created.push(path);
    }
    Ok((created, attributes_left))
}

/// The project name implied by the directory: its final component, after
/// resolving `.` and `..` against the current directory.
fn derive_name(project_dir: &Path) -> Result<String, String> {
    let absolute = std::path::absolute(project_dir)
        .map_err(|error| format!("failed to resolve {}: {error}", project_dir.display()))?;
    // `absolute` keeps `..` as written; walk the components so `inka init ..`
    // names the parent, not a directory called `..`.
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            std::path::Component::CurDir => {}
            other => resolved.push(other),
        }
    }
    resolved
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "cannot derive a project name from {}; pass --name",
                project_dir.display()
            )
        })
}

/// Whether `text` matches the identifier grammar `[A-Za-z_][A-Za-z0-9_-]*`.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Creates `path` holding `text`, failing if anything is already there.
fn create_new(path: &Path, text: &str) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// The manifest for a project called `name`, which names the policy file
/// when the project has one.
fn manifest_text(name: &str, policy: bool) -> String {
    let quote = |text: &str| toml::Value::String(text.to_owned()).to_string();
    let policy = if policy {
        format!(
            "
[policy]
# The policy: the phases of the project, and whose agreement the argument
# needs. It is not formal until its parts are accepted
# (`inka review --policy`).
file = {}
",
            quote(POLICY)
        )
    } else {
        String::new()
    };
    format!(
        "\
# inka project definition.
# The argument is read by convention: every *.inka under {ARGUMENT_DIR}/.

[project]
name = {name}
# The version of inka this project uses. An inka of another version stops
# instead of computing; change this when the project moves to another one.
inka-version = {version}
{policy}
[values]
# Values files resolving {{$var}} in descriptions.
files = [{values}]
",
        name = quote(name),
        version = quote(RUNNING_VERSION),
        values = quote(VALUES),
    )
}

/// The policy file of a new project whose phases are `phases`, the first of
/// them the current one: as `inka fmt` lays it out.
///
/// The text is generated, so a rejection here is a bad list of phases,
/// reported in the words `inka check` would use.
fn policy_text(phases: &[String]) -> Result<String, String> {
    let text = format!(
        "\
// The phases of the project, in their order, and the phase it is in now.
// Advancing the phase is an edit of `current`, accepted like every part of
// this policy: `inka review --policy`.
phases {{ {} }}
current {}
",
        phases.join(", "),
        phases.first().map_or("", String::as_str),
    );
    let mut sources = SourceMap::new();
    let file_id = sources.add_file(PathBuf::from(POLICY), text.clone());
    let parse = inka_core::policy::parse(file_id, &text);
    let errors = match inka_core::policy::phases(&parse.policy) {
        Ok(_) => parse.errors,
        Err(errors) => [parse.errors, errors].concat(),
    };
    if let Some(error) = errors.first() {
        return Err(error.message.clone());
    }
    inka_core::policy::format(file_id, &text).map_err(|errors| {
        errors
            .first()
            .map_or_else(String::new, |error| error.message.clone())
    })
}

/// The attribute that keeps git from converting the line endings of the
/// record files.
const RECORDS_ATTRIBUTE: &str = "records/*.jsonl -text";
/// The same for the stored views.
const VIEWS_ATTRIBUTE: &str = "records/views/** -text";
/// The same for the stored versions of the policy: the line is there before
/// the project has any.
const POLICIES_ATTRIBUTE: &str = "records/policies/** -text";

/// The git attributes of a new project.
fn attributes_text() -> String {
    format!(
        "\
# Written by inka init. The records are compared with the git history byte
# for byte, so git must not convert their line endings.
{RECORDS_ATTRIBUTE}
{VIEWS_ATTRIBUTE}
{POLICIES_ATTRIBUTE}
"
    )
}

/// The starter values file: valid TOML with nothing defined yet.
const VALUES_TEXT: &str = "\
# Values resolving {$var} in argument descriptions.
# Every key is referenceable as {$key}, for example:
#
# pointing_accuracy = \"0.05 deg (3σ)\"
";

/// The starter argument: an objective resting on one fiat, the smallest
/// argument `inka check` accepts.
const STARTER_TEXT: &str = "\
// The root of the argument. Replace these claims with your own.
//
// `inka check` reads it, and `inka review --as <reviewer>` walks it: each
// claim is accepted, or held with the reason. A claim that argues against
// another is listed in that one's `defeaters:`, and is answered by a claim
// listed in its own.

objective goal {
    ```
    The system meets the objective this project sets out to argue
    ```
    supporters: premise
}

fiat premise {
    ```
    A claim taken as given until structure or evidence supports it
    ```
}
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_follow_the_grammar() {
        assert!(is_identifier("M0"));
        assert!(is_identifier("_draft-2"));
        assert!(!is_identifier(""));
        assert!(!is_identifier("0M"));
        assert!(!is_identifier("phase one"));
    }

    #[test]
    fn the_manifest_quotes_names_that_need_it() {
        for policy in [false, true] {
            // Act
            let manifest = parse_manifest(&manifest_text("say \"hi\"", policy))
                .expect("a generated manifest should parse");

            // Assert
            assert_eq!(manifest.project.name, "say \"hi\"");
            assert_eq!(
                manifest.policy.map(|section| section.file),
                policy.then(|| PathBuf::from(POLICY))
            );
            assert_eq!(manifest.values.files, [PathBuf::from(VALUES)]);
        }
    }

    #[test]
    fn the_policy_declares_the_phases_with_the_first_as_the_current_one() {
        // Arrange
        let phases = ["BBM".to_owned(), "EM".to_owned()];

        // Act
        let text = policy_text(&phases).expect("the phases are ones a policy declares");

        // Assert
        let mut sources = SourceMap::new();
        let file_id = sources.add_file(PathBuf::from(POLICY), text.clone());
        let declared = inka_core::policy::phases(&inka_core::policy::parse(file_id, &text).policy)
            .expect("the phases read");
        assert_eq!(declared.order, phases);
        assert_eq!(declared.current, "BBM");
    }

    #[test]
    fn a_name_is_derived_through_dot_and_dot_dot() {
        let base = std::env::temp_dir().join("inka-init-name").join("child");
        assert_eq!(derive_name(&base), Ok("child".to_owned()));
        assert_eq!(
            derive_name(&base.join("..")),
            Ok("inka-init-name".to_owned())
        );
        assert_eq!(derive_name(&base.join(".")), Ok("child".to_owned()));
    }
}

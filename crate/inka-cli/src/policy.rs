//! The `inka policy` commands: tools for a policy file on its own.
//!
//! `inka policy canon <file>` prints the canonical form of a policy file
//! (`docs/en/design/policy-language.md` → Canonical form). With `--hashes` it
//! prints, instead, the hash of the version and of each part, one per line, as
//! a record on the policy names them. A file that does not parse is reported
//! with the same snippets as `inka check`, and nothing else is printed.
//!
//! `inka policy accounts [<role>...]` rewrites the names in the roles of
//! the policy of a project as `id(...)`
//! (`docs/en/design/policy-language.md` → Names and accounts). The
//! conversion is the core's [`accounts::convert`]; this module reads the
//! records, asks GitHub when `--online` is given, says what became of each
//! member, and writes the policy file and nothing else.

use std::io::Write;
use std::path::Path;

use inka_core::identity::Issuers;
use inka_core::policy::accounts::{self, Answered, Left, Source};
use inka_core::policy::{self, canonical};
use inka_core::records;
use inka_core::source::{Diagnostics, SourceMap};

use crate::check::Outcome;
use crate::load::load_project_view;
use crate::render::render;

/// Runs `inka policy canon` on `file`.
///
/// # Errors
///
/// Returns an error when writing to `out` or `err` fails.
pub fn canon(
    file: &Path,
    hashes: bool,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> std::io::Result<Outcome> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) => {
            writeln!(err, "error: cannot read {}: {error}", file.display())?;
            return Ok(Outcome::Failed);
        }
    };
    let mut source_map = SourceMap::new();
    let file_id = source_map.add_file(file.to_path_buf(), text.clone());
    let parse = policy::parse(file_id, &text);
    if !parse.errors.is_empty() {
        let diagnostics = Diagnostics {
            errors: parse.errors,
            warnings: Vec::new(),
        };
        render(&source_map, &diagnostics, err, color)?;
        return Ok(Outcome::Failed);
    }
    let canonical = canonical::canonical(&parse.policy);
    if hashes {
        writeln!(out, "{} version", canonical.version)?;
        for part in &canonical.parts {
            writeln!(out, "{} {}", part.hash, part.name)?;
        }
    } else {
        out.write_all(canonical.text.as_bytes())?;
    }
    Ok(Outcome::Ok)
}

/// Asks the provider for the number of the account that holds a login name
/// now: `None` when it knows no such name, and the reason when it gave no
/// answer.
pub type Ask<'a> = &'a dyn Fn(&str) -> Result<Option<String>, String>;

/// Runs `inka policy accounts` on the project at `project_dir`: converts
/// the names in `roles`, every role when none is given, and writes the
/// policy file when a name was converted. GitHub is asked through `ask`,
/// which `--online` gives; without it nothing is asked.
///
/// The outcome is a failure when nothing could be converted at all, as for
/// a role the policy does not declare or a provider that did not answer,
/// and nothing is written then; and when the numbers of a name disagree,
/// the other names converted all the same.
///
/// # Errors
///
/// Returns an error when writing to `out` or `err` fails.
pub fn accounts(
    project_dir: &Path,
    roles: &[String],
    ask: Option<Ask<'_>>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> std::io::Result<Outcome> {
    let Some(argument) = load_project_view(project_dir, err, color)? else {
        return Ok(Outcome::Failed);
    };
    let Some(section) = &argument.manifest.policy else {
        writeln!(
            err,
            "error: the project has no policy: `inka policy accounts` converts the names in the \
             roles of the policy that [policy] names in a project of format 3"
        )?;
        return Ok(Outcome::Failed);
    };
    let file = project_dir.join(&section.file);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) => {
            writeln!(err, "error: cannot read {}: {error}", file.display())?;
            return Ok(Outcome::Failed);
        }
    };
    let store = records::store_dir(project_dir, argument.view.format);
    let stored = match records::load(&store, argument.view.format, Issuers::shipped()) {
        Ok(stored) => stored,
        Err(error) => {
            writeln!(err, "error: {error}")?;
            return Ok(Outcome::Failed);
        }
    };
    let mut source_map = SourceMap::new();
    let file_id = source_map.add_file(file.clone(), text.clone());
    let mut refuse = |error: accounts::Error| match error {
        accounts::Error::Syntax(errors) => {
            let diagnostics = Diagnostics {
                errors,
                warnings: Vec::new(),
            };
            render(&source_map, &diagnostics, err, color)
        }
        unknown @ accounts::Error::UnknownRole(_) => writeln!(err, "error: {unknown}"),
    };
    let recorded = match accounts::in_records(file_id, &text, roles, &stored) {
        Ok(recorded) => recorded,
        Err(error) => {
            refuse(error)?;
            return Ok(Outcome::Failed);
        }
    };
    let mut answered = Vec::new();
    if let Some(ask) = ask {
        // The roles were found above, so the names to ask are there too.
        for name in accounts::asked(file_id, &text, roles).unwrap_or_default() {
            match ask(&name) {
                Ok(number) => answered.push(Answered { name, number }),
                Err(reason) => {
                    writeln!(
                        err,
                        "error: GitHub cannot be asked for the account of `{name}`: {reason}; \
                         nothing is written"
                    )?;
                    return Ok(Outcome::Failed);
                }
            }
        }
    }
    let conversion = match accounts::convert(file_id, &text, roles, &recorded, &answered) {
        Ok(conversion) => conversion,
        Err(error) => {
            refuse(error)?;
            return Ok(Outcome::Failed);
        }
    };
    report(&conversion, &file, &section.file, out, err)
}

/// Says what became of each member, writes the new text of the policy to
/// `file`, shown as `shown`, when a member was converted, and fails when
/// the numbers of a member disagree.
fn report(
    conversion: &accounts::Conversion,
    file: &Path,
    shown: &Path,
    out: &mut impl Write,
    err: &mut impl Write,
) -> std::io::Result<Outcome> {
    let shown = shown.display();
    let mut converted = 0;
    for member in &conversion.members {
        let (role, name) = (&member.role, &member.name);
        match &member.outcome {
            accounts::Outcome::Converted { account, source } => {
                converted += 1;
                let from = match source {
                    Source::Records => "a signed record",
                    Source::Provider => "GitHub",
                };
                writeln!(
                    out,
                    "role `{role}`: `{name}` becomes `{account}`, from {from}"
                )?;
            }
            accounts::Outcome::Left(left) => {
                writeln!(out, "role `{role}`: `{name}` is left: {}", reason(left))?;
            }
        }
    }
    let left = conversion.members.len() - converted;
    if let Some(new) = &conversion.text {
        if let Err(error) = std::fs::write(file, new) {
            writeln!(err, "error: cannot write {}: {error}", file.display())?;
            return Ok(Outcome::Failed);
        }
        let parts: Vec<String> = conversion
            .changed_roles()
            .iter()
            .map(|role| format!("`role:{role}`"))
            .collect();
        writeln!(
            out,
            "wrote `{shown}`: {converted} converted, {left} left\n\
             the version in the file is not formal until {} {} accepted again: run `inka review \
             --policy`",
            parts.join(", "),
            if parts.len() == 1 { "is" } else { "are" }
        )?;
    } else {
        writeln!(out, "nothing was converted: `{shown}` is not written")?;
    }
    if conversion.disagrees() {
        let names: Vec<String> = conversion
            .members
            .iter()
            .filter(|member| {
                matches!(
                    member.outcome,
                    accounts::Outcome::Left(Left::Disagree { .. })
                )
            })
            .map(|member| format!("`{}`", member.name))
            .collect();
        writeln!(
            err,
            "error: the numbers disagree for {}: a name that passed to another account is not \
             converted",
            names.join(", ")
        )?;
        return Ok(Outcome::Failed);
    }
    Ok(Outcome::Ok)
}

/// Why a member was left as a name, as one line says it.
fn reason(left: &Left) -> String {
    let listed = |accounts: &[accounts::Account]| {
        let each: Vec<String> = accounts
            .iter()
            .map(|account| format!("`{account}`"))
            .collect();
        each.join(" and ")
    };
    match left {
        Left::NoRecord => "no record is signed under it; `--online` asks GitHub".to_owned(),
        Left::NoRecordAndNotAsked => {
            "no record is signed under it, and Google gives no number for an address".to_owned()
        }
        Left::Unknown => "no record is signed under it, and GitHub knows no such login".to_owned(),
        Left::Disagree {
            records,
            provider: Some(provider),
        } => format!(
            "the numbers disagree: the signed records name {}, and GitHub names `{provider}`",
            listed(records)
        ),
        Left::Disagree {
            records,
            provider: None,
        } => format!(
            "the numbers disagree: the signed records name {}",
            listed(records)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A writer that refuses every write.
    struct Broken;

    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("refused"))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_write_is_returned_as_an_error() {
        // Arrange
        let dir = tempfile::TempDir::new().expect("create a temp dir");
        let path = dir.path().join("project.inkapolicy");
        std::fs::write(&path, "role lead { bob }\n").expect("write the policy");

        // Act
        let actual = canon(&path, false, &mut Broken, &mut Vec::new(), false);

        // Assert
        assert_eq!(
            actual.expect_err("the write should fail").to_string(),
            "refused"
        );
    }
}

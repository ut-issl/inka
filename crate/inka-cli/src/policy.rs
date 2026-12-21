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
//! conversion is the core's [`accounts::convert`]; [`convert`] here is the
//! whole of it on a project — it reads the records, asks GitHub when it is
//! given the means, and writes the policy file and nothing else — for the
//! command, which then says what became of each member, and for the page
//! of `inka serve` (`POST /api/accounts`), which is answered with the same.

use std::io::Write;
use std::path::{Path, PathBuf};

use inka_core::identity::Issuers;
use inka_core::policy::accounts::{self, Answered, Left, Source};
use inka_core::policy::{self, canonical};
use inka_core::records;
use inka_core::source::{Diagnostics, SourceMap};
use inka_core::storage::{FileWrite, ReadText, Storage, WorkingTree, WriteError};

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

/// Whether the policy file at the path given, with the bytes the conversion
/// reads of it, is what its caller saw: a page of `inka serve` converts the
/// policy it showed, and no other.
pub type Seen<'a> = &'a dyn Fn(&Path, &[u8]) -> bool;

/// A conversion that was made: what became of each member, and the policy
/// file, which is written when a member was converted.
#[derive(Debug)]
pub struct Converted {
    pub conversion: accounts::Conversion,
    /// The policy file, as the manifest names it.
    pub file: PathBuf,
}

/// Why a conversion was not made. Nothing was written.
#[derive(Debug)]
pub enum Failure {
    /// The project or its policy does not read: the findings were written
    /// to `err`, as `inka check` prints them.
    Diagnosed,
    /// The conversion cannot be made of this project, or of these roles.
    Refused(String),
    /// The provider gave no answer to read.
    Unanswered(String),
    /// The policy file is not what the caller saw, or changed between the
    /// reading and the write.
    Changed(String),
    /// The policy file could not be written.
    NotWritten(String),
}

/// Converts the names in `roles` of the policy of the project at
/// `project_dir`, every role when none is given, and writes the policy
/// file when a name was converted: the whole of the conversion, for the
/// command and for `inka serve` alike, so that the two write the same file.
///
/// The records of the project are read; GitHub is asked through `ask`,
/// when one is given, and not otherwise; the core converts
/// ([`accounts::convert`]); and the file is written through the working
/// tree, under the project's lock and only while it still holds what was
/// read here. With `seen`, what was read here must also be what the caller
/// saw. No record is written.
///
/// # Errors
///
/// Returns an error when writing to `err` fails.
pub fn convert(
    project_dir: &Path,
    roles: &[String],
    ask: Option<Ask<'_>>,
    seen: Option<Seen<'_>>,
    err: &mut impl Write,
    color: bool,
) -> std::io::Result<Result<Converted, Failure>> {
    let Some(argument) = load_project_view(project_dir, err, color)? else {
        return Ok(Err(Failure::Diagnosed));
    };
    let Some(section) = &argument.manifest.policy else {
        return Ok(Err(Failure::Refused(
            "the project has no policy: `inka policy accounts` converts the names in the roles \
             of the policy that [policy] names in a project of format 3"
                .to_owned(),
        )));
    };
    // As the core forms it: `inka.toml` may write `/` on every platform.
    let file = project_dir.join(section.file.components().collect::<PathBuf>());
    // The file is read through the tree it is written through: the write
    // is conditional on this reading.
    let tree = WorkingTree::new(project_dir);
    let cannot_read = |error: &dyn std::fmt::Display| {
        Failure::Refused(format!("cannot read {}: {error}", file.display()))
    };
    let bytes = match tree.read(&file) {
        Ok(bytes) => bytes,
        Err(error) => return Ok(Err(cannot_read(&error))),
    };
    if seen.is_some_and(|seen| !seen(&file, &bytes)) {
        return Ok(Err(Failure::Changed(format!(
            "{} changed after it was read; nothing was written",
            section.file.display()
        ))));
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => return Ok(Err(cannot_read(&error))),
    };
    let store = records::store_dir(project_dir, argument.view.format);
    let stored = match records::load(&store, argument.view.format, Issuers::shipped()) {
        Ok(stored) => stored,
        Err(error) => return Ok(Err(Failure::Refused(error.to_string()))),
    };
    let mut source_map = SourceMap::new();
    let file_id = source_map.add_file(file.clone(), text.clone());
    let mut refuse = |error: accounts::Error| match error {
        accounts::Error::Syntax(errors) => {
            let diagnostics = Diagnostics {
                errors,
                warnings: Vec::new(),
            };
            render(&source_map, &diagnostics, err, color).map(|()| Failure::Diagnosed)
        }
        unknown @ accounts::Error::UnknownRole(_) => Ok(Failure::Refused(unknown.to_string())),
    };
    let recorded = match accounts::in_records(file_id, &text, roles, &stored) {
        Ok(recorded) => recorded,
        Err(error) => return Ok(Err(refuse(error)?)),
    };
    let mut answered = Vec::new();
    if let Some(ask) = ask {
        // The roles were found above, so the names to ask are there too.
        for name in accounts::asked(file_id, &text, roles).unwrap_or_default() {
            match ask(&name) {
                Ok(number) => answered.push(Answered { name, number }),
                Err(reason) => {
                    return Ok(Err(Failure::Unanswered(format!(
                        "GitHub cannot be asked for the account of `{name}`: {reason}; nothing \
                         is written"
                    ))));
                }
            }
        }
    }
    let conversion = match accounts::convert(file_id, &text, roles, &recorded, &answered) {
        Ok(conversion) => conversion,
        Err(error) => return Ok(Err(refuse(error)?)),
    };
    if let Some(new) = &conversion.text {
        let write = FileWrite {
            path: &file,
            content: new.as_bytes(),
        };
        match tree.write(&tree.state(), &[write]) {
            Ok(()) => {}
            Err(changed @ WriteError::Changed { .. }) => {
                return Ok(Err(Failure::Changed(changed.to_string())));
            }
            Err(failure) => return Ok(Err(Failure::NotWritten(failure.to_string()))),
        }
    }
    Ok(Ok(Converted {
        conversion,
        file: section.file.clone(),
    }))
}

/// Asks GitHub for the number of the account that holds a login name now,
/// at the API of this build (`auth::github_api_of_this_build`): what
/// `--online` gives the command, and what a page that asks for it gives
/// `inka serve`.
///
/// # Errors
///
/// As [`crate::auth::github_account`], and when this build has no API to
/// ask.
pub fn ask_github(login: &str) -> Result<Option<String>, String> {
    crate::auth::github_account(&crate::auth::github_api_of_this_build()?, login)
}

/// Runs `inka policy accounts` on the project at `project_dir`: converts
/// the names in `roles`, every role when none is given, and writes the
/// policy file when a name was converted ([`convert`]). GitHub is asked
/// through `ask`, which `--online` gives; without it nothing is asked.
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
    match convert(project_dir, roles, ask, None, err, color)? {
        Ok(converted) => report(&converted.conversion, &converted.file, out, err),
        Err(Failure::Diagnosed) => Ok(Outcome::Failed),
        Err(
            Failure::Refused(message)
            | Failure::Unanswered(message)
            | Failure::Changed(message)
            | Failure::NotWritten(message),
        ) => {
            writeln!(err, "error: {message}")?;
            Ok(Outcome::Failed)
        }
    }
}

/// Says what became of each member, and that the policy file, shown as
/// `shown`, was written when a member was converted; fails when the numbers
/// of a member disagree.
fn report(
    conversion: &accounts::Conversion,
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
    if conversion.text.is_some() {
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

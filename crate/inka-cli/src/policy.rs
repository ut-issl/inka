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
use inka_core::storage::{FileWrite, ReadState, ReadText, Storage, WorkingTree, WriteError};

use crate::check::Outcome;
use crate::load::load_project_view_with;
use crate::place::writable;
use crate::render::{printed, render};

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
            writeln!(
                err,
                "{}",
                printed(&format!("error: cannot read {}: {error}", file.display()))
            )?;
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

/// Whether a file the conversion rests on — `inka.toml`, and the policy file
/// it names — at the path given, with the bytes the conversion reads of it,
/// is what its caller saw: a page of `inka serve` converts the policy it
/// showed, of the project it showed, and no other.
pub type Seen<'a> = &'a dyn Fn(&Path, &[u8]) -> bool;

/// A conversion that was made: what became of each member, and the policy
/// file, which is written when a member was converted.
#[derive(Debug)]
pub struct Converted {
    pub conversion: accounts::Conversion,
    /// The policy file, as the manifest names it.
    pub file: PathBuf,
}

/// Why a conversion was not made. Nothing was written, but for
/// [`Failure::Partial`].
#[derive(Debug)]
pub enum Failure {
    /// The project or its policy does not read: the findings were written
    /// to `err`, as `inka check` prints them.
    Diagnosed,
    /// The conversion cannot be made of this project, or of these roles.
    Refused(String),
    /// The provider gave no answer to read.
    Unanswered(String),
    /// A file the conversion read is not what the caller saw, or changed
    /// between the reading and the write.
    Changed(String),
    /// The policy file could not be written, and is as it was.
    NotWritten(String),
    /// The write failed after the policy file was replaced, and it could
    /// not be put back: the file may hold the conversion.
    Partial(String),
}

/// The conditional write of the working tree, as [`convert`] makes it.
type WriteThrough<'a> =
    &'a dyn Fn(&WorkingTree, &ReadState, &[FileWrite<'_>]) -> Result<(), WriteError>;

/// Converts the names in `roles` of the policy of the project at
/// `project_dir`, every role when none is given, and writes the policy
/// file when a name was converted: the whole of the conversion, for the
/// command and for `inka serve` alike, so that the two write the same file.
///
/// The project and its records are read; GitHub is asked through `ask`,
/// when one is given, and not otherwise; the core converts
/// ([`accounts::convert`]); and the file is written through the working
/// tree everything was read through, under the project's lock and only
/// while every file read here — `inka.toml`, which names the policy file,
/// the policy file, the argument, the records — still holds what was read:
/// a project that changed while GitHub answered is not written to. With
/// `seen`, what was read here of `inka.toml` and of the policy file must
/// also be what the caller saw. No record is written.
///
/// The policy file is written where its path leads inside the project,
/// through no link and into no `.git`: that is looked at when the file is
/// read and again after GitHub has answered, and the storage holds it when
/// it replaces the file, under the project's lock
/// ([`FileWrite::within`]).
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
    convert_through(
        project_dir,
        roles,
        ask,
        seen,
        &|tree, state, files| tree.write(state, files),
        err,
        color,
    )
}

/// As [`convert`], with the conditional write of the working tree made by
/// `write`.
fn convert_through(
    project_dir: &Path,
    roles: &[String],
    ask: Option<Ask<'_>>,
    seen: Option<Seen<'_>>,
    write: WriteThrough<'_>,
    err: &mut impl Write,
    color: bool,
) -> std::io::Result<Result<Converted, Failure>> {
    // Everything the conversion rests on is read through the tree the file
    // is written through: the write is conditional on all of it.
    let tree = WorkingTree::new(project_dir);
    let Some(argument) = load_project_view_with(project_dir, &tree, err, color)? else {
        return Ok(Err(Failure::Diagnosed));
    };
    let changed = |name: &dyn std::fmt::Display| {
        Failure::Changed(format!(
            "{name} changed after it was read; nothing was written"
        ))
    };
    if let Some(seen) = seen {
        let manifest = project_dir.join("inka.toml");
        // The bytes the project was loaded from: read twice with different
        // results, the state matches nothing, and the write is refused.
        let held = tree
            .read(&manifest)
            .is_ok_and(|bytes| seen(&manifest, &bytes));
        if !held {
            return Ok(Err(changed(&"inka.toml")));
        }
    }
    let Some(section) = &argument.manifest.policy else {
        return Ok(Err(Failure::Refused(
            "the project has no policy: `inka policy accounts` converts the names in the roles \
             of the policy that [policy] names"
                .to_owned(),
        )));
    };
    // As the core forms it: `inka.toml` may write `/` on every platform.
    let file = project_dir.join(section.file.components().collect::<PathBuf>());
    if let Err(message) = writable(project_dir, &file, "a conversion") {
        return Ok(Err(Failure::Refused(message)));
    }
    let cannot_read = |error: &dyn std::fmt::Display| {
        Failure::Refused(format!("cannot read {}: {error}", file.display()))
    };
    let bytes = match tree.read(&file) {
        Ok(bytes) => bytes,
        Err(error) => return Ok(Err(cannot_read(&error))),
    };
    if seen.is_some_and(|seen| !seen(&file, &bytes)) {
        return Ok(Err(changed(&section.file.display())));
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => return Ok(Err(cannot_read(&error))),
    };
    let store = records::store_dir(project_dir);
    let stored = match records::load_with(&store, &tree, Issuers::shipped()) {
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
    let held = match &conversion.text {
        Some(new) => replaced(project_dir, &tree, &file, new, write),
        // Nothing is written, and what was read is held all the same: a
        // report on a project that changed meanwhile is of another project.
        None => write(&tree, &tree.state(), &[]).map_err(|failure| match failure {
            WriteError::Changed { .. } => Failure::Changed(failure.to_string()),
            _ => Failure::NotWritten(failure.to_string()),
        }),
    };
    if let Err(failure) = held {
        return Ok(Err(failure));
    }
    Ok(Ok(Converted {
        conversion,
        file: section.file.clone(),
    }))
}

/// Replaces the policy file at `file` with `new`, through `write`, while
/// everything `tree` read still holds what it read.
fn replaced(
    project_dir: &Path,
    tree: &WorkingTree,
    file: &Path,
    new: &str,
    write: WriteThrough<'_>,
) -> Result<(), Failure> {
    // Looked at again, now that the provider has answered, for what it
    // says of a link put in the place of the file while it answered, to a
    // file of the same bytes, which is no change of what was read. The
    // storage then holds the file to the project when it replaces it,
    // under the lock: a link put there after this look is refused as well.
    writable(project_dir, file, "a conversion")
        .map_err(|message| Failure::Refused(format!("{message}; nothing was written")))?;
    let replaced = FileWrite {
        path: file,
        content: new.as_bytes(),
        within: Some(project_dir),
    };
    write(tree, &tree.state(), &[replaced]).map_err(|failure| match failure {
        WriteError::Changed { .. } => Failure::Changed(failure.to_string()),
        WriteError::Refused { .. } => Failure::Refused(failure.to_string()),
        WriteError::Left { .. } => Failure::Partial(failure.to_string()),
        _ => Failure::NotWritten(failure.to_string()),
    })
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
            | Failure::NotWritten(message)
            | Failure::Partial(message),
        ) => {
            writeln!(err, "error: {}", printed(&message))?;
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

    const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
                            [policy]\nfile = \"project.inkapolicy\"\n";
    const ROLE: &str = "role lead { bob }\n";
    const CONVERTED: &str = "role lead {\n    // bob\n    id(github:42)\n}\n";

    /// A project whose policy names `bob` as its lead.
    fn project() -> tempfile::TempDir {
        let dir = tempfile::TempDir::new().expect("create a temp dir");
        std::fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest");
        std::fs::write(dir.path().join("project.inkapolicy"), ROLE).expect("the policy");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory");
        std::fs::write(
            dir.path().join("argument/a.inka"),
            "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
        )
        .expect("the argument");
        dir
    }

    fn policy_of(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("project.inkapolicy")).expect("the policy reads")
    }

    /// Converts every role of the project at `dir`, the provider being
    /// `ask`, which may do something to the project before it answers.
    fn converting(dir: &Path, ask: Ask<'_>) -> Result<Converted, Failure> {
        convert(dir, &[], Some(ask), None, &mut Vec::new(), false).expect("the streams write")
    }

    /// The account the provider knows `bob` as.
    const ACCOUNT: &str = "42";

    #[test]
    fn a_project_that_stays_as_it_was_read_is_converted() {
        // Arrange
        let dir = project();

        // Act
        let actual = converting(dir.path(), &|_| Ok(Some(ACCOUNT.to_owned())));

        // Assert
        let converted = actual.expect("the conversion is made");
        assert_eq!(converted.conversion.changed_roles(), ["lead"]);
        assert_eq!(policy_of(dir.path()), CONVERTED);
    }

    #[test]
    fn a_policy_edited_while_the_provider_answers_is_not_written_over() {
        // Arrange: the provider answers after the policy was edited.
        let dir = project();
        let edited = "role lead { bob, carol }\n";
        let slow = |_: &str| {
            std::fs::write(dir.path().join("project.inkapolicy"), edited).expect("the edit");
            Ok(Some(ACCOUNT.to_owned()))
        };

        // Act
        let actual = converting(dir.path(), &slow);

        // Assert: a change, with the edit as it was made.
        assert!(matches!(actual, Err(Failure::Changed(_))), "{actual:?}");
        assert_eq!(policy_of(dir.path()), edited);
    }

    #[test]
    fn a_policy_edited_while_the_provider_answers_is_a_change_also_when_nothing_converts() {
        // Arrange: the provider knows no such login, so nothing would be
        // written; the policy was edited while it answered.
        let dir = project();
        let edited = "role lead { bob, carol }\n";
        let slow = |_: &str| {
            std::fs::write(dir.path().join("project.inkapolicy"), edited).expect("the edit");
            Ok(None)
        };
        let unknown = |_: &str| Ok(None);

        // Act
        let actual = converting(dir.path(), &slow);
        let unchanged = converting(project().path(), &unknown);

        // Assert: a change, and no report of a project that is no more; an
        // unchanged project is reported with nothing written.
        assert!(matches!(actual, Err(Failure::Changed(_))), "{actual:?}");
        assert_eq!(policy_of(dir.path()), edited);
        assert!(unchanged.is_ok(), "{unchanged:?}");
    }

    #[test]
    fn a_manifest_that_comes_to_name_another_policy_while_the_provider_answers_writes_nothing() {
        // Arrange: by the time the provider answers, `inka.toml` names
        // another policy file.
        let dir = project();
        let other = "role lead { erin }\n";
        std::fs::write(dir.path().join("other.inkapolicy"), other).expect("the other policy");
        let renamed = MANIFEST.replace("project.inkapolicy", "other.inkapolicy");
        let slow = |_: &str| {
            std::fs::write(dir.path().join("inka.toml"), &renamed).expect("the edit");
            Ok(Some(ACCOUNT.to_owned()))
        };

        // Act
        let actual = converting(dir.path(), &slow);

        // Assert: neither policy is written, and the manifest is as edited.
        let Err(Failure::Changed(message)) = actual else {
            panic!("a manifest that changed is a change: {actual:?}");
        };
        assert!(message.contains("inka.toml"), "{message}");
        assert_eq!(policy_of(dir.path()), ROLE);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("other.inkapolicy")).expect("the other"),
            other
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("inka.toml")).expect("the manifest"),
            renamed
        );
    }

    #[test]
    fn a_record_added_while_the_provider_answers_writes_nothing() {
        // Arrange: the records are part of what the conversion read.
        let dir = project();
        let slow = |_: &str| {
            std::fs::create_dir_all(dir.path().join("records")).expect("the store");
            std::fs::write(dir.path().join("records/erin.jsonl"), "").expect("a record file");
            Ok(Some(ACCOUNT.to_owned()))
        };

        // Act
        let actual = converting(dir.path(), &slow);

        // Assert
        assert!(matches!(actual, Err(Failure::Changed(_))), "{actual:?}");
        assert_eq!(policy_of(dir.path()), ROLE);
    }

    #[cfg(unix)]
    #[test]
    fn a_policy_swapped_for_a_link_while_the_provider_answers_is_not_written_through() {
        // Arrange: by the time the provider answers, the policy file is a
        // link to a file outside the project that holds the same bytes, so
        // nothing that was read has changed.
        let outside = tempfile::TempDir::new().expect("create a temp dir");
        let target = outside.path().join("elsewhere.inkapolicy");
        std::fs::write(&target, ROLE).expect("the target");
        let dir = project();
        let file = dir.path().join("project.inkapolicy");
        let slow = |_: &str| {
            std::fs::remove_file(&file).expect("the policy is removed");
            std::os::unix::fs::symlink(&target, &file).expect("the link");
            Ok(Some(ACCOUNT.to_owned()))
        };

        // Act
        let actual = converting(dir.path(), &slow);

        // Assert: refused, with the file outside as it was and the link
        // still a link.
        let Err(Failure::Refused(message)) = actual else {
            panic!("a write through a link is refused: {actual:?}");
        };
        assert!(
            message.ends_with(
                "is a link; a conversion writes no file through one; nothing was written"
            ),
            "{message}"
        );
        assert_eq!(std::fs::read_to_string(&target).expect("the target"), ROLE);
        assert!(
            std::fs::symlink_metadata(&file)
                .expect("the link")
                .file_type()
                .is_symlink()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_policy_swapped_for_a_link_after_the_last_look_at_it_is_refused_by_the_storage() {
        // Arrange: the conversion has looked at the path of the policy
        // file for the last time and hands the write to the storage; before
        // the storage takes the lock, the file becomes a link to a file
        // outside the project that holds the same bytes.
        let outside = tempfile::TempDir::new().expect("create a temp dir");
        let target = outside.path().join("elsewhere.inkapolicy");
        std::fs::write(&target, ROLE).expect("the target");
        let dir = project();
        let file = dir.path().join("project.inkapolicy");
        let swapped = |tree: &WorkingTree, state: &ReadState, files: &[FileWrite<'_>]| {
            std::fs::remove_file(&file).expect("the policy is removed");
            std::os::unix::fs::symlink(&target, &file).expect("the link");
            tree.write(state, files)
        };

        // Act
        let actual = converting_through(dir.path(), &swapped);

        // Assert: refused by the storage, in its words, with the file
        // outside as it was and the link still a link.
        let Err(Failure::Refused(message)) = actual else {
            panic!("a write through a link is refused: {actual:?}");
        };
        assert!(
            message.ends_with(
                "project.inkapolicy is a link, and the write goes through none; nothing was \
                 written"
            ),
            "{message}"
        );
        assert_eq!(std::fs::read_to_string(&target).expect("the target"), ROLE);
        assert!(
            std::fs::symlink_metadata(&file)
                .expect("the link")
                .file_type()
                .is_symlink()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_policy_file_that_is_a_link_is_refused_before_the_provider_is_asked() {
        // Arrange
        let outside = tempfile::TempDir::new().expect("create a temp dir");
        let target = outside.path().join("elsewhere.inkapolicy");
        std::fs::write(&target, ROLE).expect("the target");
        let dir = project();
        let file = dir.path().join("project.inkapolicy");
        std::fs::remove_file(&file).expect("the policy is removed");
        std::os::unix::fs::symlink(&target, &file).expect("the link");
        let asked = std::cell::Cell::new(false);
        let ask = |_: &str| {
            asked.set(true);
            Ok(Some(ACCOUNT.to_owned()))
        };

        // Act
        let actual = converting(dir.path(), &ask);

        // Assert
        assert!(matches!(actual, Err(Failure::Refused(_))), "{actual:?}");
        assert!(!asked.get());
        assert_eq!(std::fs::read_to_string(&target).expect("the target"), ROLE);
    }

    /// Converts as [`converting`] does, with the write of the storage
    /// answered by `write`.
    fn converting_through(dir: &Path, write: WriteThrough<'_>) -> Result<Converted, Failure> {
        convert_through(
            dir,
            &[],
            Some(&|_| Ok(Some(ACCOUNT.to_owned()))),
            None,
            write,
            &mut Vec::new(),
            false,
        )
        .expect("the streams write")
    }

    #[test]
    fn a_write_the_storage_refuses_is_said_as_not_written_and_one_it_left_behind_as_partial() {
        // Arrange: a storage that cannot write, and one that replaced the
        // file and could not put it back.
        let dir = project();
        let file = dir.path().join("project.inkapolicy");
        let refused = |_: &WorkingTree, _: &ReadState, _: &[FileWrite<'_>]| {
            Err(WriteError::Io {
                path: file.clone(),
                source: std::io::Error::other("the disk is full"),
            })
        };
        let left = |_: &WorkingTree, _: &ReadState, files: &[FileWrite<'_>]| {
            std::fs::write(files[0].path, files[0].content).expect("the file is replaced");
            Err(WriteError::Left {
                path: file.clone(),
                source: std::io::Error::other("the directory does not sync"),
                left: vec![file.clone()],
                changed: Vec::new(),
                unread: Vec::new(),
            })
        };

        // Act
        let not_written = converting_through(dir.path(), &refused);
        let before = policy_of(dir.path());
        let partial = converting_through(dir.path(), &left);

        // Assert: the first says nothing was written, and nothing was; the
        // second says what was left, and is told apart.
        let Err(Failure::NotWritten(message)) = not_written else {
            panic!("a write that is refused is not written: {not_written:?}");
        };
        assert!(
            message.ends_with("the disk is full; nothing was written"),
            "{message}"
        );
        assert_eq!(before, ROLE);
        let Err(Failure::Partial(message)) = partial else {
            panic!("a write that left the file behind is partial: {partial:?}");
        };
        assert!(message.contains("the directory does not sync"), "{message}");
        assert_eq!(policy_of(dir.path()), CONVERTED);
    }

    #[test]
    fn a_project_another_inka_keeps_locked_is_not_written() {
        // Arrange and act: another inka holds the project's lock for
        // longer than the write waits.
        let dir = project();
        let mut err = Vec::new();
        let outcome = convert_through(
            dir.path(),
            &[],
            Some(&|_| Ok(Some(ACCOUNT.to_owned()))),
            None,
            &|_, _, _| {
                Err(WriteError::Locked {
                    path: dir.path().join(".inka.lock"),
                })
            },
            &mut err,
            false,
        )
        .expect("the streams write");

        // Assert
        let Err(Failure::NotWritten(message)) = outcome else {
            panic!("a locked project is not written: {outcome:?}");
        };
        assert!(
            message.ends_with("locked; nothing was written"),
            "{message}"
        );
        assert_eq!(policy_of(dir.path()), ROLE);
    }
}

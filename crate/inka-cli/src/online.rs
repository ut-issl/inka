//! `inka eval --since <commit> --online`: the check before a shared branch.
//!
//! An evaluation is offline, and the timestamp of a record is what its
//! writer says, so `inka eval` cannot tell whether a certificate is valid
//! now. This check asks. For each signed record whose line the record store
//! holds and did not hold at the commit `--since` names — whatever brought
//! it there: a commit of the range, a file moved into the store, or the
//! working tree alone — it holds the certificate the record carries to the issuer's
//! public log, read whole and held to its chain, and to the clock: the
//! certificate must be in the log, its key must not have been stopped, and
//! it must be valid now (`docs/en/design/cli.md`, Checking added records
//! online). What fails is reported as the range check reports what a commit
//! removed: one `error:` line for each record, and the evaluation stops.
//!
//! No request is made when no signed record was added.

use std::io::{self, Write};
use std::path::Path;

use inka_core::identity::Issuers;
use inka_core::manifest::Format;
use inka_core::public_log::{Finding, PublicLog};
use inka_core::signed::added_since;
use inka_core::source::{Diagnostics, Error, SourceMap};
use inka_core::storage::ReadText;

use crate::auth;
use crate::check::Outcome;
use crate::render::render;

/// The commit the record store is compared with: as `--since` named it,
/// for what is said, and as it was resolved for the range, for what is read.
#[derive(Debug, Clone, Copy)]
pub struct At<'a> {
    /// What `--since` was given.
    pub named: &'a str,
    /// The full id of the commit that name was resolved to, once.
    pub commit: &'a str,
}

/// Checks online the signed records of the project at `project_dir`, read
/// through `reader`, added to its record store since the commit `at` names
/// ([`added_since`]).
///
/// What fails is an error on `err`, and so is a check that cannot be made:
/// the evaluation stops, and the outcome to return is the `Err`.
///
/// # Errors
///
/// Propagates any I/O error from writing to `err`.
pub fn check(
    project_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
    at: At<'_>,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Result<(), Outcome>> {
    let errors = match findings(
        project_dir,
        format,
        reader,
        at,
        &auth::Endpoints::of_this_build,
    ) {
        Ok(errors) if errors.is_empty() => return Ok(Ok(())),
        Ok(errors) => errors,
        Err(reason) => vec![reason],
    };
    let diagnostics = Diagnostics {
        errors: errors.into_iter().map(Error::unanchored).collect(),
        warnings: Vec::new(),
    };
    render(&SourceMap::new(), &diagnostics, err, color)?;
    Ok(Err(Outcome::Failed))
}

/// One message for each added signed record that fails, in the order of
/// the files and their lines, the project read through `reader`; the reason
/// the check cannot be made, as the `Err`.
fn findings(
    project_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
    at: At<'_>,
    endpoints: &dyn Fn() -> Result<auth::Endpoints, String>,
) -> Result<Vec<String>, String> {
    let since = at.named;
    let cannot = |reason: &dyn std::fmt::Display| {
        format!("the records added since `{since}` cannot be checked online: {reason}")
    };
    let added = added_since(project_dir, format, reader, Issuers::shipped(), at.commit)
        .map_err(|error| error.to_string())?;
    if let Some(reason) = added.unread {
        return Err(cannot(&format_args!(
            "what the record store held at `{since}` cannot be read from the history: {reason}"
        )));
    }
    if added.records.is_empty() {
        return Ok(Vec::new());
    }
    let endpoints = endpoints().map_err(|reason| cannot(&reason))?;
    let rows = auth::public_log(&endpoints).map_err(|reason| {
        cannot(&format_args!(
            "the public log of the issuer cannot be read: {reason}"
        ))
    })?;
    let log = PublicLog::new(&rows).map_err(|broken| {
        cannot(&format_args!(
            "the public log of the issuer is not one chain: {broken}"
        ))
    })?;
    let now = auth::now();
    Ok(added
        .records
        .iter()
        .filter_map(|signed| {
            let found = log.findings_of(signed.record.signature(), now);
            if found.is_empty() {
                return None;
            }
            let file = signed
                .path
                .strip_prefix(project_dir)
                .unwrap_or(&signed.path)
                .display();
            let said: Vec<String> = found.iter().map(ToString::to_string).collect();
            let expired = found
                .iter()
                .any(|finding| matches!(finding, Finding::Expired { .. }));
            let again = if expired {
                "; the change adds a record under a certificate that has expired: rewrite the \
                 unmerged branch so that it no longer adds this record, then record the judgement \
                 again under a current certificate"
            } else {
                ""
            };
            Some(format!(
                "{file}:{}: {}{again}",
                signed.line,
                said.join("; ")
            ))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use inka_core::graph::Side;
    use inka_core::identity::test_issuer;
    use inka_core::record::v2::{Frontend, Label, Record, RecordFields};
    use inka_core::storage::{InMemory, Unread};

    use super::*;

    /// An accept of `fiat:leaf` by `alice`, signed under a certificate of
    /// the test issuer.
    fn signed_accept() -> Record {
        let fields = RecordFields {
            target: "fiat:leaf".parse().expect("a target"),
            view_hash: "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29"
                .parse()
                .expect("a hash"),
            side: Side::Pro,
            label: Label::Accept,
            comment: None,
            re: None,
            ancestors: Vec::new(),
            tags: Vec::new(),
            approver: "alice".to_owned(),
            timestamp: "2026-12-07T00:00:00Z".parse().expect("a timestamp"),
            phase: "M0".to_owned(),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        };
        test_issuer::signed(fields, "1001", 1)
    }

    #[test]
    fn a_store_whose_base_cannot_be_read_fails_before_the_issuer_is_asked() {
        // Arrange: a signed record in the store, and a base that cannot be
        // read. Were the empty selection taken for "nothing added", the
        // check would pass without a word.
        let project = Path::new("proj");
        let storage = InMemory::new();
        storage.put(
            project.join("records/alice.jsonl"),
            format!(
                "{}\n",
                serde_json::to_string(&signed_accept()).expect("JSON")
            ),
        );
        storage.set_files_at(Err(Unread::Earlier));
        let asked = Cell::new(false);
        let endpoints = || {
            asked.set(true);
            Err("not to be asked".to_owned())
        };

        // Act
        let found = findings(
            project,
            Format::V2,
            &storage,
            At {
                named: "main",
                commit: "0123456789abcdef0123456789abcdef01234567",
            },
            &endpoints,
        );

        // Assert
        assert_eq!(
            found,
            Err(
                "the records added since `main` cannot be checked online: what the record \
                 store held at `main` cannot be read from the history: an earlier commit of the \
                 history cannot be read"
                    .to_owned()
            )
        );
        assert!(!asked.get());
    }

    /// A reader of `storage` that notes the commit the history is read at.
    struct NotingCommit<'a> {
        storage: &'a InMemory,
        commits: std::cell::RefCell<Vec<String>>,
    }

    impl ReadText for NotingCommit<'_> {
        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.storage.read(path)
        }

        fn list(&self, dir: &Path) -> io::Result<Vec<inka_core::storage::Entry>> {
            self.storage.list(dir)
        }

        fn is_file(&self, path: &Path) -> bool {
            self.storage.is_file(path)
        }

        fn files_at(
            &self,
            _project: &Path,
            _dir: &Path,
            commit: &str,
        ) -> Result<std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>, Unread> {
            self.commits.borrow_mut().push(commit.to_owned());
            Err(Unread::Earlier)
        }
    }

    #[test]
    fn the_store_is_compared_with_the_commit_the_range_resolved_and_named_as_given() {
        // Arrange: a signed record in the store. The name `main` may have
        // moved since the range was checked; what is read is the commit it
        // was resolved to then.
        let project = Path::new("proj");
        let storage = InMemory::new();
        storage.put(
            project.join("records/alice.jsonl"),
            format!(
                "{}\n",
                serde_json::to_string(&signed_accept()).expect("JSON")
            ),
        );
        let reader = NotingCommit {
            storage: &storage,
            commits: std::cell::RefCell::new(Vec::new()),
        };
        let resolved = "0123456789abcdef0123456789abcdef01234567";

        // Act
        let found = findings(
            project,
            Format::V2,
            &reader,
            At {
                named: "main",
                commit: resolved,
            },
            &|| Err("not to be asked".to_owned()),
        );

        // Assert: the history is read at the resolved commit, and what is
        // said names `main`.
        assert_eq!(*reader.commits.borrow(), [resolved]);
        let said = found.expect_err("the base cannot be read");
        assert!(
            said.starts_with("the records added since `main` cannot"),
            "{said}"
        );
    }
}

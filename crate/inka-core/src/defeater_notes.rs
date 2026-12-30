//! What a review says about a defeater it writes, in the same words for
//! every front end: whether the comment of a hold can be the text of a
//! defeater written from it, and what a write of a defeater that failed
//! part-way has left behind. The terminal prints these, and the page shows
//! them as the server sends them.

use std::path::{Path, PathBuf};

use crate::recording::Raise;
use crate::records::StoreError;
use crate::review::DecideError;
use crate::shell;

/// Why the comment of a hold cannot be the text of a defeater written from
/// it, or `None` when it can.
///
/// A comment is plain text, and the text of a block is not: `{$name}` in it
/// is read as the name of a value and `{@id}` as a reference to an item, so
/// the defeater would not say what the hold said. Such a comment is not
/// taken; the reviewer types the text.
///
/// The check is conservative: any `{$` or `{@` leaves the comment out, also
/// one that is neither, such as `{$}`, which a block reads as it is.
#[must_use]
pub fn comment_not_text(comment: &str) -> Option<&'static str> {
    if comment.contains("{$") {
        Some(
            "the comment of the hold has `{$`, which the text of a block reads as the name of a \
             value: it is not taken as the text of the defeater; type the text",
        )
    } else if comment.contains("{@") {
        Some(
            "the comment of the hold has `{@`, which the text of a block reads as a reference \
             to an item: it is not taken as the text of the defeater; type the text",
        )
    } else {
        None
    }
}

/// What a write of a defeater that failed has left behind, in words for
/// the reviewer: `None` when it left nothing.
///
/// A write that fails puts back the files it had replaced, and then nothing
/// of it remains: the error says that nothing was written, and there is
/// nothing to add. When not all of it was put back, the error names the
/// files that were left, and says of each how it was left. The note adds
/// what to do, and claims of the source only what the error establishes:
///
/// - no file outside the record store `store` was left: the source was put
///   back, and the defeater is not in it;
/// - the source was left as the write made it, which was read and compared:
///   the defeater is in it;
/// - the source was changed by something else, or could not be read: what
///   is in it is not known, and the reviewer is told to look.
///
/// Whenever the source may hold the defeater, the steps are conditional and
/// in one order: look at the source, run the check, start a session, and
/// release the hold the defeater was to be written from only once a hold is
/// in force on the new defeater. A defeater of the same kind and view hash
/// under the same node may count as registered already, so a session does
/// not always place one, and the check does not always name it.
///
/// Every command names `project` and `approver`, so that none of them falls
/// on another project or is recorded as another reviewer. The text is as
/// the paths and names are; a front end makes it safe to show.
#[must_use]
pub fn left_by(
    error: &DecideError,
    raise: &Raise,
    store: &Path,
    project: &Path,
    approver: &str,
) -> Option<String> {
    let DecideError::Store(StoreError::WriteLeft {
        left,
        changed,
        unread,
        ..
    }) = error
    else {
        return None;
    };
    // The defeater by its full id, which is how the commands name it.
    let id = &raise.raised_id();
    let on = &raise.on;
    // The path and the name as one word each, however they are written: a
    // space or a quote in them is quoted so that the command runs as shown.
    let at = shell::word(&project.display().to_string(), cfg!(windows));
    let approver = shell::word(approver, cfg!(windows));
    let review = format!("inka review --path {at} --as {approver}");
    let every = || left.iter().chain(changed).chain(unread);
    let of_the_source = |paths: &[PathBuf]| paths.iter().any(|path| !path.starts_with(store));
    // A record file among what was left, however it was left: the records
    // of this operation may then be in the store, the release of the hold
    // among them.
    let records_left = every().any(|path| {
        path.starts_with(store)
            && path
                .extension()
                .is_some_and(|extension| extension == "jsonl")
    });
    if !every().any(|path| !path.starts_with(store)) {
        if records_left {
            let look = match raise.from_hold {
                Some(hold) => format!(
                    "see with `{review} --list` whether the hold {hold} it was to be written \
                     from is still in force before trying again; if it was released, place a \
                     hold on `{on}` again with its reason, `{review} {on} --hold --comment \
                     <why>`, since the defeater that was to take its place is not there"
                ),
                None => format!(
                    "see with `{review} --list` whether a hold was recorded for `{id}`: it \
                     would be a hold without a target, to be released, before the defeater is \
                     raised again"
                ),
            };
            return Some(format!(
                "note: the source was put back, and the defeater `{id}` is not in it; a record \
                 file is among the files named above, so the records of this operation may be \
                 in the store: {look}"
            ));
        }
        let next = match raise.from_hold {
            Some(hold) => format!(
                "the hold {hold} it was to be written from stands, and the conversion can be \
                 tried again"
            ),
            None => "it can be raised again".to_owned(),
        };
        // Of the files left nothing is claimed: a record may name a view
        // among them, and `inka check` is what says the store is sound.
        return Some(format!(
            "note: the source was put back, and the defeater `{id}` is not in it: the files \
             named above are of the record store, and records may name them — `inka check \
             {at}` says whether the store is sound; {next}"
        ));
    }
    // The records were to follow the source: they are not there unless a
    // record file was left too.
    let records = if records_left {
        "and its records may or may not be in the store"
    } else {
        "and without its records"
    };
    let source = if of_the_source(left) {
        format!(
            "the source was left as this write made it, with the defeater `{id}` in it \
             {records}"
        )
    } else {
        format!(
            "whether the defeater `{id}` is in the source is not known: look at it, and see \
             that the defeater is there and is listed under `defeaters:` of `{on}`"
        )
    };
    let released = raise.from_hold.map_or_else(String::new, |hold| {
        format!(
            "; release the hold {hold} it was to be written from only once a hold is in force \
             on `{id}`, with `{review} --release {hold} --comment <why>`"
        )
    });
    Some(format!(
        "note: {source}. If it is there: run `inka check {at}`; start `{review}`, which \
         registers a defeater that is not registered; see with `{review} --list` that a hold \
         is in force on `{id}`, and if none is, place one with `{review} {id} --hold --comment \
         <why>`{released}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_whose_path_has_a_quote_is_named_so_that_the_commands_run() {
        // Arrange: a project under a path with a space and an apostrophe,
        // whose source was left as the write made it.
        let project = Path::new("/tmp/O'Brien project");
        let store = project.join("records");
        let error = DecideError::Store(StoreError::WriteLeft {
            path: project.join("argument/a.inka"),
            source: std::io::Error::other("the disk is full"),
            left: vec![project.join("argument/a.inka")],
            changed: Vec::new(),
            unread: Vec::new(),
        });
        let raise = Raise {
            on: "leaf".to_owned(),
            id: "doubt".to_owned(),
            description: "text".to_owned(),
            until: None,
            from_hold: None,
        };

        // Act
        let note = left_by(&error, &raise, &store, project, "o'neil").expect("something was left");

        // Assert: one word each, the quotes kept, as the shell of the
        // platform reads it.
        let (at, approver) = if cfg!(windows) {
            (r#""/tmp/O'Brien project""#, r#""o'neil""#)
        } else {
            (r"'/tmp/O'\''Brien project'", r"'o'\''neil'")
        };
        assert!(note.contains(&format!("`inka check {at}`")), "{note}");
        assert!(
            note.contains(&format!("inka review --path {at} --as {approver}")),
            "{note}"
        );
    }

    #[test]
    fn a_defeater_left_in_a_namespace_is_named_by_its_full_id() {
        // Arrange: a defeater raised on `power::leaf`, whose source was left
        // as the write made it.
        let project = Path::new("/tmp/project");
        let store = project.join("records");
        let error = DecideError::Store(StoreError::WriteLeft {
            path: project.join("argument/power/a.inka"),
            source: std::io::Error::other("the disk is full"),
            left: vec![project.join("argument/power/a.inka")],
            changed: Vec::new(),
            unread: Vec::new(),
        });
        let raise = Raise {
            on: "power::leaf".to_owned(),
            id: "doubt".to_owned(),
            description: "text".to_owned(),
            until: None,
            from_hold: None,
        };

        // Act
        let note = left_by(&error, &raise, &store, project, "carol").expect("something was left");

        // Assert: the note and the command that holds the defeater name it
        // in its namespace, as `inka review` takes it.
        assert!(note.contains("the defeater `power::doubt` in it"), "{note}");
        assert!(
            note.contains("inka review --path /tmp/project --as carol power::doubt --hold"),
            "{note}"
        );
        assert!(!note.contains("`doubt`"), "{note}");
    }

    #[test]
    fn a_comment_that_names_a_value_is_not_the_text_of_a_defeater() {
        assert_eq!(comment_not_text("the mass is too high"), None);
        assert!(
            comment_not_text("the mass is {$mass}")
                .is_some_and(|why| why.contains("type the text"))
        );
    }

    #[test]
    fn a_comment_that_refers_to_an_item_is_not_the_text_of_a_defeater() {
        assert!(
            comment_not_text("each {@rw} is too heavy")
                .is_some_and(|why| why.contains("`{@`") && why.contains("type the text"))
        );
        assert_eq!(comment_not_text("write to rw@example.org {now}"), None);
    }
}

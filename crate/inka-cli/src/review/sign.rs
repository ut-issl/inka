//! `inka review --sign-holds`: the unsigned holds a person with a valid
//! certificate takes over as signed ones, one at a time (`spec.md`,
//! Identity, Signing again).
//!
//! Which holds are offered is the core's to say
//! ([`inka_core::sign_again::offered`]), and the signed hold is written by
//! [`core_review::apply`], conditional on what was read for it
//! ([`Operation::SignAgain`]). This module reads, shows, asks and says what
//! came of it.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use inka_core::argument::{Argument, load_argument_with};
use inka_core::counting::HoldRuling;
use inka_core::hash::ViewHash;
use inka_core::identity::{Issuers, Signer};
use inka_core::judge::{self, Judge};
use inka_core::record::v2::{Frontend, Record, RecordId};
use inka_core::records;
use inka_core::review::{self as core_review, DecideError, Operation, Reviewer};
use inka_core::sign_again;
use inka_core::storage::WorkingTree;
use inka_core::view::Property;

use super::single::line_v2;
use super::walk::{Offer, QUIT, SKIP, choose, offer};
use super::{
    Frame, Request, Screen, Session, comment_lines, fail, frame, has_changed, sanitize, wrap,
};
use crate::check::Outcome;

/// Signs the hold on screen again.
const SIGN: Offer = offer("si", 'g', "n");

/// One reading of the project for one hold: what it is shown from and what
/// the write of its signing again is conditional on.
struct Reading {
    storage: WorkingTree,
    argument: Argument,
    store: PathBuf,
    records: records::Records,
}

impl Reading {
    fn take(project_dir: &Path) -> Result<Self, String> {
        let storage = WorkingTree::new(project_dir);
        let argument = load_argument_with(project_dir, &storage)
            .map_err(|_| "the project no longer checks; run `inka check` to see why".to_owned())?;
        let store = records::store_dir(project_dir, argument.view.format);
        // Read through the storage the hold is written through, so that the
        // write is conditional on the records it was offered from.
        let records = records::load_to_record_with(
            &store,
            argument.view.format,
            &storage,
            Issuers::shipped(),
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            storage,
            argument,
            store,
            records,
        })
    }

    /// The holds offered to `signer` that this session has not passed by.
    ///
    /// # Errors
    ///
    /// Says why the holds cannot be read under the policy of the project,
    /// such as a rule that names a phase the policy does not declare:
    /// nothing is then known to be offered, which is not the same as
    /// nothing being offered.
    fn offered(&self, signer: &Signer, passed: &HashSet<RecordId>) -> Result<Vec<&Record>, String> {
        let ruling =
            HoldRuling::of(&self.argument, &self.records).map_err(|error| error.to_string())?;
        Ok(
            sign_again::offered(&ruling, self.records.on_nodes(), signer)
                .into_iter()
                .filter(|hold| !passed.contains(&hold.id()))
                .collect(),
        )
    }

    /// How many holds are offered to `signer`, those passed by included.
    fn left(&self, signer: &Signer) -> Result<usize, String> {
        Ok(self.offered(signer, &HashSet::new())?.len())
    }
}

/// Runs `inka review --sign-holds` on the project at `project_dir`, for the
/// reviewer of `request`, who signs with the device of `request`.
pub(super) fn run(
    project_dir: &Path,
    request: &Request,
    session: &mut Session<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    let Some(device) = request.device.as_ref() else {
        return fail(
            "--sign-holds signs with a valid certificate on this device, and none signs here; \
             nothing is written",
            err,
            color,
        );
    };
    if !session.input_is_tty {
        return fail(
            "standard input is not a terminal; --sign-holds asks about each hold, and signs one \
             only when it is chosen",
            err,
            color,
        );
    }
    let signer = device.signer();
    let screen = session.screen;
    // The holds passed by — skipped, or not recorded — which are not offered
    // again in this session.
    let mut passed: HashSet<RecordId> = HashSet::new();
    let mut taken = 0usize;
    let mut failed = 0usize;
    let mut introduced = false;
    loop {
        let reading = match Reading::take(project_dir) {
            Ok(reading) => reading,
            Err(message) => return fail(&message, err, color),
        };
        let offered = match reading.offered(signer, &passed) {
            Ok(offered) => offered,
            Err(message) => return fail(&message, err, color),
        };
        let Some(hold) = offered.first().copied() else {
            if introduced {
                // The holds passed by are still unsigned.
                let left = match reading.left(signer) {
                    Ok(left) => left,
                    Err(message) => return fail(&message, err, color),
                };
                writeln!(out, "holds signed: {taken}; {}", left_to_sign(left))?;
            } else {
                writeln!(out, "no unsigned hold to sign")?;
            }
            break;
        };
        if !introduced {
            writeln!(
                out,
                "Signing a hold takes it on as your own judgement, as {}: the name an unsigned \
                 hold was recorded under cannot be verified.",
                sanitize(&judge::person(
                    signer.reviewer(),
                    Some(signer.display_name())
                ))
            )?;
            introduced = true;
        }
        let place = (
            passed.len() + taken + 1,
            passed.len() + taken + offered.len(),
        );
        show(&reading, hold, place, screen, out)?;
        let id = hold.id();
        match choose(session, out, &[SIGN, SKIP, QUIT])? {
            'g' => {}
            's' => {
                passed.insert(id);
                continue;
            }
            _ => {
                let left = match reading.left(signer) {
                    Ok(left) => left,
                    Err(message) => return fail(&message, err, color),
                };
                writeln!(out, "holds signed: {taken}; {}", left_to_sign(left))?;
                break;
            }
        }
        match sign(project_dir, request, &reading, id, session, out, err, color)? {
            Signed::Yes => taken += 1,
            Signed::Changed => {}
            Signed::Failed => {
                failed += 1;
                passed.insert(id);
            }
        }
    }
    Ok(if failed == 0 {
        Outcome::Ok
    } else {
        Outcome::Failed
    })
}

/// What came of signing one hold again.
enum Signed {
    Yes,
    /// Nothing was written, which is no failure: the project is no longer
    /// what was read for the hold, and that was said.
    Changed,
    /// Nothing was written, which is a failure: it was said.
    Failed,
}

/// Signs the hold `id` again on `reading`, and says what came of it.
#[allow(clippy::too_many_arguments)]
fn sign(
    project_dir: &Path,
    request: &Request,
    reading: &Reading,
    id: RecordId,
    session: &mut Session<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Signed> {
    let Some(device) = request.device.as_ref() else {
        unreachable!("a session that signs holds has a device");
    };
    let format = reading.argument.view.format;
    let reviewer = Reviewer {
        storage: &reading.storage,
        records_dir: &reading.store,
        approver: &request.approver,
        phase: &reading.argument.manifest.phases.current,
        policy_canonical: reading.argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: Issuers::shipped(),
        device: Some(device),
    };
    let written = core_review::apply(
        &reviewer,
        project_dir,
        &reading.argument,
        None,
        Operation::SignAgain { hold: id },
        (session.now)(),
    );
    match written {
        Ok(written) => {
            let written = written.into_nodes();
            let file = format!(
                "{}/{}.jsonl",
                records::store_name(format),
                records::file_stem(&reading.store, format, &request.approver)
            );
            for record in &written {
                writeln!(out, "{} in {file}", line_v2(record, session.screen))?;
            }
            Ok(Signed::Yes)
        }
        // Nothing was written: the records are read again, and what is
        // offered then is shown.
        Err(error) if changed(&error, project_dir, device.signer(), id) => {
            writeln!(
                out,
                "{}; the records have changed since this hold was shown: showing what is \
                 offered as they read now",
                sanitize(&error.to_string())
            )?;
            Ok(Signed::Changed)
        }
        Err(error) => {
            fail(&error.to_string(), err, color)?;
            err.flush()?;
            Ok(Signed::Failed)
        }
    }
}

/// Whether nothing was written because the project is no longer what was
/// read for the hold `id`. A refusal is one too when the hold is no longer
/// offered to `signer` as the project reads now: the record that refuses it
/// landed after the hold was shown.
fn changed(error: &DecideError, project_dir: &Path, signer: &Signer, id: RecordId) -> bool {
    has_changed(error)
        || (matches!(error, DecideError::Refused(_))
            && Reading::take(project_dir).is_ok_and(|now| {
                // A project whose holds no longer read is not known to
                // have stopped offering the hold: the refusal is said.
                now.offered(signer, &HashSet::new())
                    .is_ok_and(|offered| !offered.iter().any(|hold| hold.id() == id))
            }))
}

fn left_to_sign(left: usize) -> String {
    match left {
        0 => "no unsigned hold is left to sign".to_owned(),
        1 => "1 unsigned hold is left to sign".to_owned(),
        _ => format!("{left} unsigned holds are left to sign"),
    }
}

/// Shows `hold`, the `place.0`th of `place.1`, with the name it was recorded
/// under, its comment, and the stored local view it was placed on.
fn show(
    reading: &Reading,
    hold: &Record,
    place: (usize, usize),
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    let rule = screen.dim();
    let header = format!(
        "{} {} ",
        rule.apply_to("──"),
        format_args!("[{}/{}] Unsigned hold", place.0, place.1)
    );
    let fill = screen
        .width
        .saturating_sub(console::measure_text_width(&header));
    writeln!(out, "\n{header}{}", rule.apply_to("─".repeat(fill)))?;
    writeln!(
        out,
        "  {} on {}",
        hold.id(),
        screen.target(hold.target().kind(), hold.target().id())
    )?;
    writeln!(
        out,
        "  recorded by {}",
        sanitize(&Judge::of(hold).to_string())
    )?;
    let comment = hold.comment().unwrap_or_default();
    for (index, line) in wrap(comment, screen.width.saturating_sub(4 + 9))
        .iter()
        .enumerate()
    {
        let label = if index == 0 { "comment:" } else { "" };
        writeln!(out, "  {label:<9}{line}")?;
    }
    write_stored_view(reading, hold.view_hash(), screen, out)?;
    writeln!(out)
}

/// The stored local view `hash` names, as the terminal shows it, or that it
/// is not stored.
fn write_stored_view(
    reading: &Reading,
    hash: ViewHash,
    screen: Screen,
    out: &mut impl Write,
) -> io::Result<()> {
    let spelled = hash.to_string();
    let hex = spelled.rsplit(':').next().unwrap_or(&spelled);
    let file = format!(
        "{}/{}/{hex}.json",
        records::store_name(reading.argument.view.format),
        records::VIEWS_DIR
    );
    let view = match records::load_view_with(&reading.store, hash, &reading.storage) {
        Ok(Some(view)) => view,
        Ok(None) => {
            return writeln!(
                out,
                "  the local view it was placed on is not stored: {file} is not there"
            );
        }
        Err(error) => {
            return writeln!(
                out,
                "  the local view it was placed on cannot be shown: {}",
                sanitize(&error.to_string())
            );
        }
    };
    writeln!(
        out,
        "  the local view it was placed on, as {file} holds it:"
    )?;
    // Four columns of indent, then the frame's own four.
    let width = screen.width.saturating_sub(4 + 4);
    // Every comment the view holds is shown above what it is on: the view
    // hash covers each of them, so each is part of what is signed.
    let comment = |anchor: &str, indent: &str, out: &mut dyn Write| -> io::Result<()> {
        for line in comment_lines(view.comments.get(anchor).map(String::as_str), screen) {
            writeln!(out, "{indent}{line}")?;
        }
        Ok(())
    };
    comment("block", "    ", out)?;
    for line in frame(
        &wrap(&view.description, width),
        None,
        &[],
        Frame::Child,
        screen,
    ) {
        writeln!(out, "    {line}")?;
    }
    comment(Property::Until.name(), "    ", out)?;
    if let Some(deadline) = &view.deadline {
        writeln!(out, "    until: {}", sanitize(&deadline.until))?;
    }
    comment(Property::Promote.name(), "    ", out)?;
    if let Some(promote) = view.deadline.as_ref().and_then(|deadline| deadline.promote) {
        writeln!(out, "    promote: {}", promote.name())?;
    }
    for (property, entries) in [
        (Property::Supporters, &view.supporters),
        (Property::Defeaters, &view.defeaters),
    ] {
        comment(property.name(), "    ", out)?;
        if entries.is_empty() {
            continue;
        }
        writeln!(
            out,
            "    {}",
            screen.key().apply_to(format!("{}:", property.name()))
        )?;
        for entry in entries {
            for line in comment_lines(entry.comment.as_deref(), screen) {
                writeln!(out, "      {line}")?;
            }
            for line in frame(
                &wrap(&entry.description, width.saturating_sub(2)),
                None,
                &[],
                Frame::Child,
                screen,
            ) {
                writeln!(out, "      {line}")?;
            }
        }
    }
    // The comment on `test:` or `veriq:`, whichever the bind has, above
    // what its hash is made with.
    comment(Property::Test.name(), "    ", out)?;
    comment(Property::Veriq.name(), "    ", out)?;
    if let Some(interface) = &view.interface_hash {
        writeln!(out, "    interface hash: {}", sanitize(interface))?;
    }
    if let Some(evidence) = &view.evidence {
        writeln!(
            out,
            "    evidence, not imported: {} {}",
            evidence.kind.name(),
            sanitize(&evidence.reference)
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;
    use std::path::Path;

    use inka_core::identity::{Device, Issuers, Provider, test_issuer};
    use inka_core::record::Timestamp;

    use super::super::{Action, Decision, Request, Screen, Session, run};
    use crate::check::Outcome;
    use crate::device::{self, Found};

    const PLAIN: Screen = Screen {
        color: false,
        width: 60,
    };

    /// `root` rests on `leaf` and is argued against by `doubt`, which
    /// `answer` argues against in turn.
    const ARGUMENT: &str = "objective root {\n  ```\n  the root claim\n  ```\n  supporters: leaf\n  \
         defeaters: doubt\n}\n\n\
         fiat leaf {\n  ```\n  taken as given\n  ```\n}\n\n\
         fiat doubt {\n  ```\n  the claim is too strong\n  ```\n  defeaters: answer\n}\n\n\
         fiat answer {\n  ```\n  it is not\n  ```\n}\n";

    fn project() -> tempfile::TempDir {
        project_of(ARGUMENT)
    }

    /// A project whose argument is `argument`.
    fn project_of(argument: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"sign\"\nformat = 2\n\n[phases]\norder = [\"M0\"]\ncurrent = \
             \"M0\"\n\n[values]\nfiles = []\n",
        )
        .expect("the manifest writes");
        fs::create_dir(dir.path().join("argument")).expect("the directory creates");
        fs::write(dir.path().join("argument/arg.inka"), argument).expect("the argument writes");
        dir
    }

    /// A project of format 3 whose argument is `ARGUMENT`, under a policy
    /// with the phase `M0` and `rules`.
    fn project_under(rules: &str) -> tempfile::TempDir {
        let dir = project();
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"sign\"\nformat = 3\n\n[values]\nfiles = []\n\n[policy]\nfile = \
             \"project.inkapolicy\"\n",
        )
        .expect("the manifest writes");
        fs::write(
            dir.path().join("project.inkapolicy"),
            format!("phases {{ M0 }}\ncurrent M0\n\n{rules}"),
        )
        .expect("the policy writes");
        dir
    }

    /// A clock that never gives the same instant twice.
    fn tick() -> Timestamp {
        static SECONDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let seconds = SECONDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!(
            "2026-12-01T{:02}:{:02}:{:02}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
        .parse()
        .expect("an instant")
    }

    /// A configuration directory with a device key and a certificate of the
    /// test issuer for `reviewer` of the GitHub account `account`, valid at
    /// any time, as `inka auth` leaves them.
    fn configured(reviewer: &str, account: &str, seed: u8) -> tempfile::TempDir {
        configured_until(reviewer, account, seed, u64::MAX)
    }

    /// As [`configured`], with a certificate valid up to `valid_before`
    /// (Unix seconds).
    fn configured_until(
        reviewer: &str,
        account: &str,
        seed: u8,
        valid_before: u64,
    ) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir creates");
        let key = test_issuer::device_key(seed);
        let certificate = test_issuer::Grant {
            reviewer,
            provider: Provider::GitHub,
            account,
            display_name: "Iwata Satoru",
            valid_after: 0,
            valid_before,
        }
        .issue(key.public_key(), &test_issuer::current());
        let key_file = dir.path().join(device::KEY_FILE);
        fs::write(
            &key_file,
            key.to_openssh(ssh_key::LineEnding::LF)
                .expect("the key writes")
                .as_bytes(),
        )
        .expect("the key file writes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&key_file, fs::Permissions::from_mode(0o600))
                .expect("the permissions change");
        }
        fs::write(
            dir.path().join(device::CERTIFICATE_FILE),
            format!(
                "{}\n",
                certificate.to_openssh().expect("the certificate writes")
            ),
        )
        .expect("the certificate file writes");
        dir
    }

    /// The device the configuration directory `config` holds, as the
    /// command finds it there.
    fn device_in(config: &Path) -> Device {
        match device::find(config, Issuers::shipped(), 1_000) {
            Found::Valid(device) => *device,
            other => panic!("a valid device, not {other:?}"),
        }
    }

    fn iwata() -> Device {
        device_in(configured("iwata", "1001", 6).path())
    }

    /// Runs `request` over `dir` with `answers` typed on a terminal.
    fn run_request(dir: &Path, request: &Request, answers: &str) -> (Outcome, String, String) {
        run_request_at(dir, request, answers, &mut tick)
    }

    /// As [`run_request`], with the clock `now`, which is read once for
    /// each record, just before it is written.
    fn run_request_at(
        dir: &Path,
        request: &Request,
        answers: &str,
        now: &mut dyn FnMut() -> Timestamp,
    ) -> (Outcome, String, String) {
        let mut input = Cursor::new(answers.as_bytes().to_owned());
        let session = Session {
            input: &mut input,
            input_is_tty: true,
            now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir, request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        (
            outcome,
            String::from_utf8(out).expect("UTF-8"),
            String::from_utf8(err).expect("UTF-8"),
        )
    }

    /// Records `decision` as `approver`, signed with `device` when given.
    fn decide(dir: &Path, approver: &str, device: Option<Device>, decision: Decision) -> String {
        let request = Request {
            approver: approver.to_owned(),
            device,
            choice: inka_core::queue::QueueChoice::default(),
            verbose: false,
            action: Action::Single { decision },
        };
        let (outcome, out, err) = run_request(dir, &request, "");
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        out
    }

    fn hold(dir: &Path, approver: &str, target: &str, comment: &str) -> String {
        decide(
            dir,
            approver,
            None,
            Decision::Hold {
                target: target.to_owned(),
                comment: Some(comment.to_owned()),
            },
        );
        last_id(dir, approver)
    }

    /// The identifier of the last record of `approver`.
    fn last_id(dir: &Path, approver: &str) -> String {
        let text = fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
            .expect("the records read");
        let line = text.lines().last().expect("a record");
        // A record v2 in a project of format 2, a record v3 in one of
        // format 3.
        inka_core::record::v2::Record::from_line(line)
            .map(|record| record.id())
            .or_else(|_| inka_core::record::v3::Recorded::from_line(line).map(|record| record.id()))
            .expect("a record")
            .to_string()
    }

    /// `inka review --sign-holds` over `dir`, signing with `device`, with
    /// `answers` typed.
    fn sign_holds(dir: &Path, device: Device, answers: &str) -> (Outcome, String, String) {
        let request = Request {
            approver: device.signer().reviewer().to_owned(),
            device: Some(device),
            choice: inka_core::queue::QueueChoice::default(),
            verbose: false,
            action: Action::SignHolds,
        };
        run_request(dir, &request, answers)
    }

    /// Every file of the store with its bytes, by path.
    fn store(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        let mut directories = vec![dir.join("records")];
        while let Some(directory) = directories.pop() {
            let Ok(entries) = fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    directories.push(path);
                } else {
                    let name = path
                        .strip_prefix(dir)
                        .expect("in the project")
                        .to_string_lossy()
                        .replace('\\', "/");
                    files.push((name, fs::read(&path).expect("the file reads")));
                }
            }
        }
        files.sort();
        files
    }

    fn parsed(dir: &Path, approver: &str) -> Vec<serde_json::Value> {
        fs::read_to_string(dir.join(format!("records/{approver}.jsonl")))
            .map(|text| {
                text.lines()
                    .map(|line| serde_json::from_str(line).expect("JSON"))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The holds the session offered, by identifier, in the order shown.
    fn offered(transcript: &str) -> Vec<String> {
        transcript
            .lines()
            .filter_map(|line| line.strip_prefix("  sha256:"))
            .map(|rest| {
                format!(
                    "sha256:{}",
                    rest.split_whitespace().next().expect("the digits")
                )
            })
            .collect()
    }

    #[test]
    fn an_unsigned_hold_with_no_release_or_only_an_unsigned_one_is_offered() {
        let dir = project();
        let plain = hold(dir.path(), "sato", "leaf", "not given yet");
        let unsigned_release = hold(dir.path(), "kato", "doubt", "too strong");
        decide(
            dir.path(),
            "kato",
            None,
            Decision::Release {
                hold: unsigned_release.clone(),
                comment: Some("withdrawn".to_owned()),
            },
        );

        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\ns\n");

        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert_eq!(offered(&out), [unsigned_release, plain], "{out}");
        assert!(
            out.ends_with("holds signed: 0; 2 unsigned holds are left to sign\n"),
            "{out}"
        );
    }

    #[test]
    fn an_unsigned_hold_an_effective_release_refers_to_is_not_offered() {
        let dir = project();
        let released = hold(dir.path(), "sato", "leaf", "not given yet");
        let left = hold(dir.path(), "sato", "doubt", "too strong");
        let suzuki = device_in(configured("suzuki", "2002", 7).path());
        decide(
            dir.path(),
            "suzuki",
            Some(suzuki),
            Decision::Release {
                hold: released,
                comment: Some("given now".to_owned()),
            },
        );

        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\n");

        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert_eq!(offered(&out), [left], "{out}");
    }

    #[test]
    fn a_hold_whose_only_signed_release_a_release_rule_does_not_allow_is_offered() {
        // Only the holder releases: suzuki's signed release of sato's hold
        // ends nothing, and settles nothing.
        let dir = project_under("release * {\n    require: holder\n}\n");
        let held = hold(dir.path(), "sato", "leaf", "not given yet");
        let suzuki = device_in(configured("suzuki", "2002", 7).path());
        decide(
            dir.path(),
            "suzuki",
            Some(suzuki),
            Decision::Release {
                hold: held.clone(),
                comment: Some("given now".to_owned()),
            },
        );

        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\n");

        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert_eq!(offered(&out), [held], "{out}");
    }

    #[test]
    fn a_policy_whose_rule_names_a_phase_it_does_not_declare_fails_and_says_why() {
        // An unsigned hold recorded while the policy read; a `release` rule
        // then names `MISSING`, which `phases` does not list.
        let dir = project_under("release * {\n    require: holder\n}\n");
        hold(dir.path(), "sato", "leaf", "not given yet");
        let before = store(dir.path());
        fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { M0 }\ncurrent M0\n\nrelease * when phase == MISSING {\n    require: \
             any(1)\n}\n",
        )
        .expect("the policy writes");

        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "g\n");

        // The hold is not said to be absent: the command fails with the
        // rule's fault, and writes nothing.
        assert!(matches!(outcome, Outcome::Failed), "{out}{err}");
        assert!(!out.contains("no unsigned hold to sign"), "{out}");
        assert!(
            err.contains(
                "a rule of the policy names the phase `MISSING`, which its `phases` does not list"
            ),
            "{err}"
        );
        assert_eq!(store(dir.path()), before);
    }

    #[test]
    fn a_hold_whose_only_signed_release_was_made_in_a_front_end_left_out_is_offered() {
        // Releases count when made in the browser; suzuki's was made in
        // `inka review`.
        let dir =
            project_under("release * {\n    require: any(1)\n    only: frontend(browser)\n}\n");
        let held = hold(dir.path(), "sato", "leaf", "not given yet");
        let suzuki = device_in(configured("suzuki", "2002", 7).path());
        decide(
            dir.path(),
            "suzuki",
            Some(suzuki),
            Decision::Release {
                hold: held.clone(),
                comment: Some("given now".to_owned()),
            },
        );

        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\n");

        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert_eq!(offered(&out), [held], "{out}");
    }

    #[test]
    fn signing_appends_one_signed_hold_that_says_the_same_and_leaves_every_line_as_it_was() {
        // Arrange: iwata has a signed record already, so the file the hold
        // is appended to is not new.
        let dir = project();
        let id = hold(
            dir.path(),
            "sato",
            "leaf",
            "not given yet\nask the supplier",
        );
        hold(dir.path(), "kato", "doubt", "too strong");
        decide(
            dir.path(),
            "iwata",
            Some(iwata()),
            Decision::Abstain {
                target: "root".to_owned(),
                comment: None,
            },
        );
        let before = store(dir.path());

        // Act: kato's hold, in the file read first, is skipped, and sato's signed.
        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\ng\n");

        // Assert: what was said.
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert!(
            out.starts_with(
                "Signing a hold takes it on as your own judgement, as ✓ Iwata Satoru <iwata>: \
                 the name an unsigned hold was recorded under cannot be verified.\n"
            ),
            "{out}"
        );
        assert!(
            out.contains("> recorded hold of fiat:leaf in records/iwata.jsonl\n"),
            "{out}"
        );
        assert!(
            out.ends_with("holds signed: 1; 1 unsigned hold is left to sign\n"),
            "{out}"
        );

        // Every file is as it was, but for one line more in iwata's.
        let after = store(dir.path());
        assert_eq!(after.len(), before.len());
        for ((path, was), (same, is)) in before.iter().zip(&after) {
            assert_eq!(path, same);
            if path == "records/iwata.jsonl" {
                assert!(is.starts_with(was), "{path} keeps its lines");
                let added = &is[was.len()..];
                assert_eq!(
                    String::from_utf8_lossy(added).lines().count(),
                    1,
                    "one line is added"
                );
            } else {
                assert_eq!(was, is, "{path} is as it was");
            }
        }

        // The line is a signed hold of iwata that says what sato's says.
        let original = parsed(dir.path(), "sato").remove(0);
        let signed = parsed(dir.path(), "iwata").pop().expect("the new line");
        for field in [
            "target",
            "view_hash",
            "side",
            "comment",
            "ancestors",
            "tags",
        ] {
            assert_eq!(signed[field], original[field], "{field}");
        }
        assert_eq!(signed["label"], "hold");
        assert_eq!(signed["approver"], "iwata");
        assert_eq!(signed["frontend"], "review");
        assert!(signed["sig"].is_string(), "{signed}");
        assert_eq!(signed["re"], serde_json::Value::Null);
        assert_ne!(last_id(dir.path(), "iwata"), id);
    }

    /// A project of format 3 whose argument is [`ARGUMENT`] and whose
    /// policy is `policy`, when there is one.
    fn project_of_format_3(policy: Option<&str>) -> tempfile::TempDir {
        let dir = project();
        let section = match policy {
            Some(text) => {
                fs::write(dir.path().join("project.inkapolicy"), text).expect("the policy writes");
                "\n[policy]\nfile = \"project.inkapolicy\"\n"
            }
            None => "",
        };
        fs::write(
            dir.path().join("inka.toml"),
            format!("[project]\nname = \"sign\"\nformat = 3\n\n[values]\nfiles = []\n{section}"),
        )
        .expect("the manifest writes");
        dir
    }

    #[test]
    fn in_a_project_of_format_3_a_hold_is_signed_as_a_record_v3_and_not_offered_again() {
        use inka_core::manifest::Format;
        use inka_core::record::v2::Label;

        const WITH_PHASES: &str = "phases { pdr, cdr }\ncurrent pdr\n\naccept fiat * {\n    \
                                   require: any(1)\n}\n";
        for (policy, phase) in [(Some(WITH_PHASES), Some("pdr")), (None, None)] {
            // Arrange: an unsigned hold of sato, a record v3.
            let dir = project_of_format_3(policy);
            decide(
                dir.path(),
                "sato",
                None,
                Decision::Hold {
                    target: "leaf".to_owned(),
                    comment: Some("not given yet".to_owned()),
                },
            );
            let version = inka_core::argument::load_argument(dir.path())
                .unwrap_or_else(|rejected| panic!("it loads: {:?}", rejected.diagnostics))
                .policy_canonical
                .map(|policy| policy.version.to_string());
            assert_eq!(version.is_some(), policy.is_some());
            let original = parsed(dir.path(), "sato").remove(0);
            assert_eq!(original["v"], 3);

            // Act
            let (outcome, out, err) = sign_holds(dir.path(), iwata(), "g\n");
            let (outcome_again, again, err_again) = sign_holds(dir.path(), iwata(), "");

            // Assert: what was said.
            assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
            assert!(
                out.contains("> recorded hold of fiat:leaf in records/iwata.jsonl\n"),
                "{out}"
            );
            assert!(
                out.ends_with("holds signed: 1; no unsigned hold is left to sign\n"),
                "{out}"
            );
            // The store reads, with the signature verified: one signed hold
            // of iwata more, a record v3 that names the policy in the file
            // and its phase, or neither where there is none.
            let records = inka_core::records::load(
                &dir.path().join("records"),
                Format::V3,
                Issuers::shipped(),
            )
            .expect("the store reads, and the signature verifies");
            let [signed, unsigned] = records.on_nodes() else {
                panic!("the hold and its signed one: {records:?}");
            };
            assert_eq!(unsigned.approver(), "sato");
            assert_eq!(signed.approver(), "iwata");
            assert_eq!(signed.version(), 3);
            assert_eq!(signed.label(), Label::Hold);
            assert_eq!(signed.policy_hash(), version.as_deref());
            assert_eq!(signed.phase(), phase);
            assert_eq!(
                signed.signer().map(inka_core::identity::Signer::reviewer),
                Some("iwata")
            );
            assert_eq!(signed.target(), unsigned.target());
            assert_eq!(signed.view_hash(), unsigned.view_hash());
            assert_eq!(signed.comment(), unsigned.comment());
            let line = parsed(dir.path(), "iwata").pop().expect("the new line");
            assert_eq!(line["v"], 3);
            assert_eq!(line["reviewer"], "iwata");
            assert_eq!(line["phase"], serde_json::json!(phase));
            // And the hold is not offered a second time.
            assert!(matches!(outcome_again, Outcome::Ok), "{again}{err_again}");
            assert_eq!(again, "no unsigned hold to sign\n");
        }
    }

    #[test]
    fn the_local_view_shown_is_the_stored_one_the_hold_names() {
        // Arrange: the text of `leaf` is edited after the hold was placed.
        let dir = project();
        hold(dir.path(), "sato", "leaf", "not given yet");
        let source = dir.path().join("argument/arg.inka");
        let text = fs::read_to_string(&source).expect("the argument reads");
        fs::write(&source, text.replace("taken as given", "given at last"))
            .expect("the argument writes");
        let original = parsed(dir.path(), "sato").remove(0);
        let hash = original["view_hash"].as_str().expect("a hash").to_owned();
        let hex = hash.trim_start_matches("sha256:");

        // Act
        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\n");

        // Assert: the text the hold was placed on, from the file it names,
        // and not the text the node has now.
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert!(
            out.contains(&format!(
                "  the local view it was placed on, as records/views/{hex}.json holds it:\n    \
                 ╭────────────────╮\n    │ taken as given │\n    ╰────────────────╯\n"
            )),
            "{out}"
        );
        assert!(!out.contains("given at last"), "{out}");
        assert!(
            out.contains("  recorded by ? sato on the command line\n  comment: not given yet\n"),
            "{out}"
        );

        // When the file is gone, that is said.
        fs::remove_file(dir.path().join(format!("records/views/{hex}.json")))
            .expect("the view is removed");
        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\n");
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert!(
            out.contains(&format!(
                "  the local view it was placed on is not stored: records/views/{hex}.json is \
                 not there\n"
            )),
            "{out}"
        );
    }

    #[test]
    fn a_release_recorded_after_a_hold_is_shown_stops_the_write_and_the_session_goes_on() {
        // Arrange: kato's hold is offered first, sato's next.
        let dir = project();
        let released = hold(dir.path(), "kato", "doubt", "too strong");
        let next = hold(dir.path(), "sato", "leaf", "not given yet");
        let before = store(dir.path());
        // Just before the signed hold is written, suzuki releases kato's
        // hold, signed: what was offered is no longer what the records say.
        let mut first = true;
        let mut now = || {
            if std::mem::take(&mut first) {
                let suzuki = device_in(configured("suzuki", "2002", 7).path());
                decide(
                    dir.path(),
                    "suzuki",
                    Some(suzuki),
                    Decision::Release {
                        hold: released.clone(),
                        comment: Some("weaker now".to_owned()),
                    },
                );
            }
            tick()
        };
        let iwata = iwata();
        let request = Request {
            approver: iwata.signer().reviewer().to_owned(),
            device: Some(iwata),
            choice: inka_core::queue::QueueChoice::default(),
            verbose: false,
            action: Action::SignHolds,
        };

        // Act: kato's hold is signed, and sato's skipped.
        let (outcome, out, err) = run_request_at(dir.path(), &request, "g\ns\n", &mut now);

        // Assert: nothing was written for kato's hold, which is not offered
        // again; sato's comes next, and the session ends well.
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert_eq!(err, "");
        // The rule read the release and refused, and the refusal is taken
        // for the change it is.
        assert!(
            out.contains(&format!(
                "> the hold {released} is not signed again: signed releases end it; the \
                 records have changed since this hold was shown: showing what is offered as they \
                 read now\n"
            )),
            "{out}"
        );
        assert_eq!(offered(&out), [released, next], "{out}");
        assert!(out.contains("── [1/1] Unsigned hold"), "{out}");
        assert!(
            out.ends_with("holds signed: 0; 1 unsigned hold is left to sign\n"),
            "{out}"
        );
        assert!(!dir.path().join("records/iwata.jsonl").exists(), "{out}");
        // The store is what it was, and suzuki's release.
        let after = store(dir.path());
        assert_eq!(after.len(), before.len() + 1);
        assert!(before.iter().all(|file| after.contains(file)));
        assert!(after.iter().any(|(path, _)| path == "records/suzuki.jsonl"));
    }

    #[test]
    fn a_hold_that_cannot_be_signed_fails_the_session_which_goes_on_to_the_next() {
        // Arrange: a certificate that ends before the records are made
        // (2026-11-30), on a device that finds it valid when it is read.
        let dir = project();
        let first = hold(dir.path(), "kato", "doubt", "too strong");
        let second = hold(dir.path(), "sato", "leaf", "not given yet");
        let before = store(dir.path());
        let ending = device_in(configured_until("iwata", "1001", 6, 1_795_996_800).path());

        // Act: both are chosen.
        let (outcome, out, err) = sign_holds(dir.path(), ending, "g\ng\n");

        // Assert: each is said to have failed, the session went on to the
        // second, nothing was written, and the command fails.
        assert!(matches!(outcome, Outcome::Failed), "{out}{err}");
        assert_eq!(offered(&out), [first, second], "{out}");
        assert_eq!(err.matches("error").count(), 2, "{err}");
        assert!(
            out.ends_with("holds signed: 0; 2 unsigned holds are left to sign\n"),
            "{out}"
        );
        assert_eq!(store(dir.path()), before);
    }

    #[test]
    fn every_comment_the_stored_view_holds_is_shown_above_what_it_is_on() {
        // Arrange: a comment on `until:` and `promote:` of a fiat, on
        // `test:` of a bind and on `veriq:` of another, each held.
        let dir = project_of(
            "\
objective root {
  ```
  the root claim
  ```
  supporters: leaf, tested, solved
}

fiat leaf {
  ```
  taken as given
  ```
  // revisit at CDR
  //
  // once the model lands
  until: M0
  promote: bind // once the rig exists
}

bind tested {
  ```
  it holds in the cold
  ```
  // the cold case
  test: \"cold::holds\"
}

bind solved {
  ```
  it is solved
  ```
  // the shipped check
  veriq: \"aocs.check\"
}
",
        );
        for target in ["leaf", "tested", "solved"] {
            hold(dir.path(), "sato", target, "not yet");
        }

        // Act
        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\ns\ns\n");

        // Assert: each comment is above its field.
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert!(
            out.contains(
                "    ╰────────────────╯\n    // revisit at CDR\n    //\n    // once the model \
                 lands\n    until: M0\n    // once the rig exists\n    promote: bind\n"
            ),
            "{out}"
        );
        assert!(
            out.contains("    // the cold case\n    evidence, not imported: test cold::holds\n"),
            "{out}"
        );
        assert!(
            out.contains(
                "    // the shipped check\n    evidence, not imported: veriq aocs.check\n"
            ),
            "{out}"
        );
    }

    #[test]
    fn a_hold_the_signer_has_signed_again_is_not_offered_to_them_again() {
        let dir = project();
        let id = hold(dir.path(), "sato", "leaf", "not given yet");
        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "g\n");
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert!(
            out.ends_with(
                "recorded hold of fiat:leaf in records/iwata.jsonl\nholds signed: 1; no unsigned \
                 hold is left to sign\n"
            ),
            "{out}"
        );

        // Run again: nothing is offered to iwata, and nothing is written.
        let before = store(dir.path());
        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "");
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert_eq!(out, "no unsigned hold to sign\n");
        assert_eq!(store(dir.path()), before);

        // To another reviewer it still is.
        let suzuki = device_in(configured("suzuki", "2002", 7).path());
        let (_, out, _) = sign_holds(dir.path(), suzuki, "s\n");
        assert_eq!(offered(&out), [id], "{out}");
    }

    #[test]
    fn unsigned_accepts_resolveds_releases_and_abstains_are_never_offered() {
        let dir = project();
        for decision in [
            Decision::Accept {
                target: "leaf".to_owned(),
                comment: None,
            },
            Decision::Resolved {
                target: "doubt".to_owned(),
                comment: None,
            },
            Decision::Abstain {
                target: "root".to_owned(),
                comment: None,
            },
        ] {
            decide(dir.path(), "sato", None, decision);
        }
        let released = hold(dir.path(), "kato", "answer", "not so");
        decide(
            dir.path(),
            "kato",
            None,
            Decision::Release {
                hold: released.clone(),
                comment: Some("so after all".to_owned()),
            },
        );
        let abstained = hold(dir.path(), "kato", "root", "too broad");
        decide(
            dir.path(),
            "tanaka",
            None,
            Decision::AbstainOn {
                hold: abstained.clone(),
                comment: None,
            },
        );

        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "s\ns\n");

        // Only the two holds: the one with an unsigned release, and the one
        // abstained on.
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert_eq!(offered(&out), [released, abstained], "{out}");
    }

    #[test]
    fn quitting_says_how_many_are_left_and_no_device_or_no_terminal_writes_nothing() {
        let dir = project();
        hold(dir.path(), "sato", "leaf", "not given yet");
        hold(dir.path(), "sato", "doubt", "too strong");
        let before = store(dir.path());

        let (outcome, out, err) = sign_holds(dir.path(), iwata(), "q\n");
        assert!(matches!(outcome, Outcome::Ok), "{out}{err}");
        assert!(
            out.ends_with(
                "si[g]n  [s]kip  [q]uit > holds signed: 0; 2 unsigned holds are left to sign\n"
            ),
            "{out}"
        );
        assert_eq!(store(dir.path()), before);

        // Without a device.
        let request = Request {
            approver: "iwata".to_owned(),
            device: None,
            choice: inka_core::queue::QueueChoice::default(),
            verbose: false,
            action: Action::SignHolds,
        };
        let (outcome, _, err) = run_request(dir.path(), &request, "g\n");
        assert!(matches!(outcome, Outcome::Failed));
        assert!(
            err.contains("--sign-holds signs with a valid certificate"),
            "{err}"
        );
        assert_eq!(store(dir.path()), before);

        // Without a terminal.
        let request = Request {
            approver: "iwata".to_owned(),
            device: Some(iwata()),
            choice: inka_core::queue::QueueChoice::default(),
            verbose: false,
            action: Action::SignHolds,
        };
        let mut input = Cursor::new(b"g\n".to_vec());
        let mut now = tick;
        let session = Session {
            input: &mut input,
            input_is_tty: false,
            now: &mut now,
            screen: PLAIN,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run(dir.path(), &request, session, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");
        assert!(matches!(outcome, Outcome::Failed));
        assert!(
            String::from_utf8_lossy(&err).contains("standard input is not a terminal"),
            "{}",
            String::from_utf8_lossy(&err)
        );
        assert_eq!(store(dir.path()), before);
    }
}

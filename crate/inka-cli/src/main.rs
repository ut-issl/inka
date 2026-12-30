//! Command-line interface for inka.

mod auth;
mod check;
mod cli;
mod device;
mod eval;
mod export;
mod fmt;
mod init;
mod items;
mod load;
mod online;
mod place;
mod policy;
mod render;
mod review;
mod serve;
mod signed;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use clap::Parser;

use inka_core::record::node::same_name;

use crate::check::Outcome;
use crate::cli::{Cli, Command, PolicyCommand};
use crate::render::printed;

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(Outcome::Ok) => ExitCode::SUCCESS,
        Ok(Outcome::Failed) => ExitCode::FAILURE,
        Err(error) => {
            // Failing to even write diagnostics is itself a hard error.
            let _ = writeln!(io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Dispatches a parsed command, writing any diagnostics to standard error.
fn run(cli: Cli) -> io::Result<Outcome> {
    // `NO_COLOR` counts only when present and non-empty, matching the wider
    // ecosystem's reading of the convention.
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
    let color_choice = cli.color;
    let color = color_choice.resolve(no_color, io::stderr().is_terminal());
    match cli.command {
        Command::Init { path, name, phases } => {
            run_init(&path, &init::Options { name, phases }, color)
        }
        Command::Auth(args) => run_auth(args),
        Command::Check {
            path,
            single_points,
        } => run_check(&path, single_points, color),
        Command::Serve {
            path,
            host,
            port,
            assets,
            approver,
        } => {
            let options = serve::Options {
                host,
                port,
                assets,
                reviewer: None,
            };
            run_serve(&path, options, approver.as_deref(), color)
        }
        Command::Eval {
            path,
            json,
            tags,
            since,
            verbose,
            signed_by,
            online,
        } => {
            let shown = eval::Shape {
                json,
                tags: &tags,
                since: since.as_deref(),
                verbose,
                online,
            };
            run_eval(&path, &shown, signed_by.as_deref(), color)
        }
        Command::Review {
            path,
            approver,
            list,
            all,
            sign_holds,
            tags,
            verbose,
            states,
            namespaces,
            order,
            policy,
            replaces,
            online,
            decision,
        } => {
            let action = review_action(decision, list, all, sign_holds);
            let action = policy_action(action, policy, replaces, all, online);
            let identity = match review_identity(approver.as_deref(), &action)? {
                Ok(identity) => identity,
                Err(outcome) => return Ok(outcome),
            };
            let request = review::Request {
                approver: identity.approver,
                device: identity.device,
                choice: inka_core::queue::QueueChoice::new(states, &tags, &namespaces, order),
                verbose,
                action,
            };
            run_review(
                &path,
                &request,
                color,
                review_screen(color_choice, no_color),
            )
        }
        Command::Fmt { path, check } => run_fmt(&path, check, color),
        Command::Policy { command } => run_policy(command, color_choice, no_color),
        Command::Items {
            path,
            kinds,
            tags,
            json,
        } => run_items(&path, json, &kinds, &tags, color),
        Command::Export { path } => run_export(&path, color),
    }
}

/// Runs `inka check`. ariadne emits a report as many small writes and
/// stderr is unbuffered, so they are batched and flushed once at the end.
fn run_check(path: &std::path::Path, single_points: bool, color: bool) -> io::Result<Outcome> {
    let mut err = io::BufWriter::new(io::stderr().lock());
    let outcome = check::run(path, single_points, &mut err, color)?;
    err.flush()?;
    Ok(outcome)
}

/// Runs `inka items`, with both streams buffered and flushed once at the end.
fn run_items(
    path: &std::path::Path,
    json: bool,
    kinds: &[inka_core::view::ItemKind],
    tags: &[String],
    color: bool,
) -> io::Result<Outcome> {
    let shape = items::Shape { json, kinds, tags };
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::BufWriter::new(io::stderr().lock());
    let outcome = items::run(path, &shape, &mut out, &mut err, color)?;
    err.flush()?;
    out.flush()?;
    Ok(outcome)
}

/// Runs `inka export`, with both streams buffered and flushed once at the end.
fn run_export(path: &std::path::Path, color: bool) -> io::Result<Outcome> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::BufWriter::new(io::stderr().lock());
    let outcome = export::run(path, &mut out, &mut err, color)?;
    err.flush()?;
    out.flush()?;
    Ok(outcome)
}

/// Runs `inka fmt`, with both streams buffered and flushed once at the end.
fn run_fmt(path: &std::path::Path, check: bool, color: bool) -> io::Result<Outcome> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::BufWriter::new(io::stderr().lock());
    let outcome = fmt::run(path, check, &mut out, &mut err, color)?;
    err.flush()?;
    out.flush()?;
    Ok(outcome)
}

/// Runs `inka init`, listing the created paths on standard output.
/// Runs `inka serve`, recording as the reviewer `--as` gives, `given`, or
/// as the reviewer of a valid certificate on this device, signed; read-only
/// without either.
fn run_serve(
    path: &std::path::Path,
    mut options: serve::Options,
    given: Option<&str>,
    color: bool,
) -> io::Result<Outcome> {
    // Unbuffered: the listening address and any warning must reach the
    // operator before the server blocks.
    let mut err = io::stderr().lock();
    // A server that listens beyond loopback records nothing, so without
    // `--as` it is read-only whatever the device holds; with `--as` it is
    // refused as it starts.
    if given.is_none() && !options.host.is_loopback() {
        // Said, so that one who expects the certificate to record knows
        // why nothing does. Whether the certificate is valid is not asked.
        if device::certificate_on_this_device() {
            writeln!(
                err,
                "inka serve: read-only: a server that listens beyond this machine does not \
                 record, even with the certificate on this device"
            )?;
        }
    } else {
        options.reviewer = match recording_identity(given, "the server is read-only", &mut err)? {
            Ok(identity) => identity.map(|identity| serve::ReviewerOptions {
                approver: identity.approver,
                device: identity.device,
            }),
            Err(outcome) => return Ok(outcome),
        };
    }
    serve::run(path, &options, &mut err, color)
}

/// Runs `inka auth`: the code to enter and what is made go to standard
/// error, unbuffered, so the user sees the code while inka waits; who the
/// device records as goes to standard output.
///
/// With `--stop`, `inka auth --stop` instead: it asks its questions on the
/// terminal, and needs `--yes` when there is none.
fn run_auth(args: cli::AuthArgs) -> io::Result<Outcome> {
    let cli::AuthArgs {
        provider,
        display_name,
        stop,
        yes,
    } = args;
    let provider = match provider {
        cli::LoginProvider::Github => auth::Provider::GitHub,
        cli::LoginProvider::Google => auth::Provider::Google,
    };
    let display_name = display_name.as_deref();
    let mut err = io::stderr().lock();
    let endpoints = match auth::Endpoints::of_this_build() {
        Ok(endpoints) => endpoints,
        Err(message) => {
            writeln!(err, "error: {}", printed(&message))?;
            return Ok(Outcome::Failed);
        }
    };
    let mut out = io::stdout().lock();
    if let Some(fingerprint) = stop {
        let request = auth::StopRequest {
            provider,
            fingerprint: fingerprint.as_deref(),
            yes,
            endpoints: &endpoints,
        };
        return auth::stop(
            device::config_dir().as_deref(),
            &request,
            &mut auth::Terminal,
            &mut out,
            &mut err,
        );
    }
    let request = auth::Request {
        provider,
        display_name,
        endpoints: &endpoints,
    };
    auth::run(
        device::config_dir().as_deref(),
        &request,
        &mut out,
        &mut err,
    )
}

/// What this device has to sign with as a session that records starts: the
/// certificate is renewed first when it is due (`auth::renew_if_due`), and
/// what is warned of goes to `warnings`.
fn device_at_start(warnings: &mut Vec<String>) -> device::Found {
    auth::renew_if_due(
        device::config_dir().as_deref(),
        device::on_this_device(),
        auth::Endpoints::of_this_build(),
        &auth::now,
        warnings,
    )
}

/// Who a session given `given` with `--as` records as, by the certificate
/// on this device: a warning for a certificate that cannot be used is
/// written to `err`, saying `without_as` of what follows when there is no
/// `--as`, and so is the error that ends the command when `--as`
/// names another reviewer than the certificate, whose outcome is then the
/// `Err`. `Ok(None)` when there is no reviewer.
fn recording_identity(
    given: Option<&str>,
    without_as: &str,
    err: &mut impl Write,
) -> io::Result<Result<Option<device::Identity>, Outcome>> {
    let mut warnings = Vec::new();
    let found = device_at_start(&mut warnings);
    report_identity(given, found, without_as, warnings, err)
}

/// [`recording_identity`] once the device is read: `found` on it, and the
/// `warnings` reading it gave.
fn report_identity(
    given: Option<&str>,
    found: device::Found,
    without_as: &str,
    mut warnings: Vec<String>,
    err: &mut impl Write,
) -> io::Result<Result<Option<device::Identity>, Outcome>> {
    let identity = device::identity(given, found, without_as, &mut warnings);
    for warning in warnings {
        writeln!(err, "{}", printed(&warning))?;
    }
    match identity {
        Ok(identity) => Ok(Ok(identity)),
        Err(message) => {
            writeln!(err, "error: {}", printed(&message))?;
            Ok(Err(Outcome::Failed))
        }
    }
}

/// The form of `inka review` its flags ask for.
fn review_action(
    decision: cli::ReviewFlags,
    list: bool,
    all: bool,
    sign_holds: bool,
) -> review::Action {
    match decision.decision() {
        Some(decision) => review::Action::Single { decision },
        None if list => review::Action::List,
        None if sign_holds => review::Action::SignHolds,
        None => review::Action::Interactive { all },
    }
}

/// `action`, the form the flags of `inka review` ask for, as the review of
/// the parts of the policy when `policy` is given: `--policy`, with what
/// `--replaces` states, and with `--online`.
fn policy_action(
    action: review::Action,
    policy: bool,
    replaces: Option<String>,
    all: bool,
    online: bool,
) -> review::Action {
    if !policy {
        return action;
    }
    let form = match action {
        review::Action::Single { decision } => review::PolicyForm::Single { decision },
        review::Action::List => review::PolicyForm::List,
        _ => review::PolicyForm::Interactive { all },
    };
    review::Action::Policy {
        replaces,
        form,
        online,
    }
}

/// Who `inka review` given `given` with `--as` records as, and signs as
/// when it signs holds again, or whose queue it shows when it lists; the
/// outcome the command ends with when there is no one, or `--as` is refused.
fn review_identity(
    given: Option<&str>,
    action: &review::Action,
) -> io::Result<Result<device::Identity, Outcome>> {
    let lists = matches!(
        action,
        review::Action::List
            | review::Action::Policy {
                form: review::PolicyForm::List,
                ..
            }
    );
    if let (true, Some(given)) = (lists, given) {
        // The queue records nothing, so `--as` may name another reviewer
        // than the certificate: the queue is then that reviewer's, unsigned.
        let mut warnings = Vec::new();
        let found = match device_at_start(&mut warnings) {
            device::Found::Valid(device) if !same_name(given, device.signer().reviewer()) => {
                device::Found::Nothing
            }
            found => found,
        };
        return Ok(
            match report_identity(
                Some(given),
                found,
                "records are written unsigned, under --as",
                warnings,
                &mut io::stderr(),
            )? {
                Ok(Some(identity)) => Ok(identity),
                Ok(None) => unreachable!("`--as` gives a reviewer"),
                Err(outcome) => Err(outcome),
            },
        );
    }
    if let review::Action::SignHolds = action {
        let mut warnings = Vec::new();
        let found = device_at_start(&mut warnings);
        for warning in warnings {
            writeln!(io::stderr(), "{warning}")?;
        }
        return signing_identity(given, found);
    }
    Ok(
        match recording_identity(
            given,
            "records are written unsigned, under --as",
            &mut io::stderr(),
        )? {
            Ok(Some(identity)) => Ok(identity),
            Ok(None) => Err(missing_reviewer()),
            Err(outcome) => Err(outcome),
        },
    )
}

/// Who `inka review --sign-holds` given `given` with `--as` signs as, with
/// `found` on this device: the reviewer of a valid certificate, which
/// `--as` may only repeat. Without one there is nothing to sign with, which
/// is said, and the outcome the command ends with is the `Err`.
fn signing_identity(
    given: Option<&str>,
    found: device::Found,
) -> io::Result<Result<device::Identity, Outcome>> {
    let mut err = io::stderr();
    let missing = match &found {
        device::Found::Valid(_) => None,
        device::Found::Nothing => Some("there is none".to_owned()),
        device::Found::Unusable(reason) => Some(format!("it cannot sign: {reason}")),
    };
    if let Some(missing) = missing {
        writeln!(
            err,
            "error: --sign-holds signs with the certificate on this device, and {missing}; \
             nothing is written; `inka auth` gets a certificate"
        )?;
        return Ok(Err(Outcome::Failed));
    }
    let mut warnings = Vec::new();
    match device::identity(given, found, "", &mut warnings) {
        Ok(Some(identity)) => Ok(Ok(identity)),
        Ok(None) => unreachable!("a valid certificate gives a reviewer"),
        Err(message) => {
            writeln!(err, "error: {}", printed(&message))?;
            Ok(Err(Outcome::Failed))
        }
    }
}

/// Ends `inka review` with the usage error for a missing `--as`, as the
/// parser gives it when the flag is required: a device without a valid
/// certificate has no other reviewer to record as.
fn missing_reviewer() -> Outcome {
    use clap::CommandFactory;
    // Parsing again with `--as` required exits with the parser's own
    // message and status.
    let _ = Cli::command()
        .mut_subcommand("review", |review| {
            review.mut_arg("approver", |approver| approver.required(true))
        })
        .get_matches();
    Outcome::Failed
}

/// How `inka review` presents its standard output. The queue goes there, so
/// that stream — not the one diagnostics go to — decides its colour and its
/// width.
fn review_screen(color_choice: cli::ColorChoice, no_color: bool) -> review::Screen {
    review::Screen {
        color: color_choice.resolve(no_color, io::stdout().is_terminal()),
        width: console::Term::stdout()
            .size_checked()
            .map_or(review::Screen::DEFAULT_WIDTH, |(_, columns)| {
                usize::from(columns)
            }),
    }
}

/// Runs `inka review` on the process's own terminal streams and clock.
fn run_review(
    path: &std::path::Path,
    request: &review::Request,
    color: bool,
    screen: review::Screen,
) -> io::Result<Outcome> {
    let stdin = io::stdin();
    let input_is_tty = stdin.is_terminal();
    let mut input = stdin.lock();
    let mut now = review::now;
    let session = review::Session {
        input: &mut input,
        input_is_tty,
        now: &mut now,
        screen,
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::BufWriter::new(io::stderr().lock());
    let outcome = review::run(path, request, session, &mut out, &mut err, color)?;
    err.flush()?;
    out.flush()?;
    Ok(outcome)
}

/// `inka eval`: the evaluation `shown` asks for, or, with `--signed-by`,
/// the list of the records that key signed in its place.
fn run_eval(
    path: &std::path::Path,
    shown: &eval::Shape<'_>,
    signed_by: Option<&str>,
    color: bool,
) -> io::Result<Outcome> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::BufWriter::new(io::stderr().lock());
    let outcome = match signed_by {
        Some(key_id) => signed::run(path, key_id, shown.json, &mut out, &mut err, color)?,
        None => eval::run(path, shown, &mut out, &mut err, color)?,
    };
    err.flush()?;
    out.flush()?;
    Ok(outcome)
}

fn run_init(path: &std::path::Path, options: &init::Options, color: bool) -> io::Result<Outcome> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::BufWriter::new(io::stderr().lock());
    let outcome = init::run(path, options, &mut out, &mut err, color)?;
    err.flush()?;
    out.flush()?;
    Ok(outcome)
}

/// Runs an `inka policy` subcommand.
fn run_policy(
    command: PolicyCommand,
    color_choice: cli::ColorChoice,
    no_color: bool,
) -> io::Result<Outcome> {
    let color = color_choice.resolve(no_color, io::stderr().is_terminal());
    match command {
        PolicyCommand::Canon { file, hashes } => {
            let mut out = io::BufWriter::new(io::stdout().lock());
            let mut err = io::BufWriter::new(io::stderr().lock());
            let outcome = policy::canon(&file, hashes, &mut out, &mut err, color)?;
            err.flush()?;
            out.flush()?;
            Ok(outcome)
        }
        PolicyCommand::Accounts {
            roles,
            path,
            online,
        } => {
            let mut out = io::BufWriter::new(io::stdout().lock());
            let mut err = io::BufWriter::new(io::stderr().lock());
            let ask: Option<policy::Ask<'_>> = if online {
                Some(&policy::ask_github)
            } else {
                None
            };
            let outcome = policy::accounts(&path, &roles, ask, &mut out, &mut err, color)?;
            err.flush()?;
            out.flush()?;
            Ok(outcome)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_of_the_device_reaches_the_terminal_with_its_controls_as_code_points() {
        // Arrange: a certificate that cannot sign, for a reason that
        // carries an escape sequence and an override.
        let found = device::Found::Unusable("it reads \u{1b}[2J\u{202E}odd".to_owned());
        let mut err = Vec::new();

        // Act
        let identity = report_identity(Some("alice"), found, "", Vec::new(), &mut err)
            .expect("writing to a vec succeeds");

        // Assert: the session goes on unsigned under the name given, as it
        // does for any such certificate, and the reason is read, not run.
        let identity = identity.ok().flatten().expect("an identity");
        assert_eq!(identity.approver, "alice");
        assert!(identity.device.is_none());
        assert_eq!(
            String::from_utf8(err).expect("UTF-8"),
            "warning: the certificate on this device cannot sign: it reads \
             <U+001B>[2J<U+202E>odd; records are written unsigned, under --as; `inka auth` gets a \
             new certificate\n"
        );
    }
}

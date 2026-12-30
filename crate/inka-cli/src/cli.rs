//! Command-line surface: the `inka` binary and the subcommands it dispatches.
//!
//! Only argument parsing lives here. Each subcommand's behavior is a separate
//! module, so the surface stays a thin description of the command tree.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use clap::{ArgGroup, Parser, Subcommand, ValueEnum};

/// Structured argumentation with accountable acceptances.
#[derive(Debug, Parser)]
#[command(name = "inka", version, about)]
pub struct Cli {
    /// When to colour output.
    #[arg(long, value_enum, default_value = "auto", global = true)]
    pub color: ColorChoice,

    #[command(subcommand)]
    pub command: Command,
}

/// The arguments of `inka auth`.
#[derive(Debug, clap::Args)]
pub struct AuthArgs {
    /// The provider of the account to log in with: a GitHub account, whose
    /// login is the reviewer name, or a Google account, whose verified email
    /// address is.
    #[arg(long, value_enum, default_value = "github")]
    pub provider: LoginProvider,
    /// The name shown beside the reviewer name in what this device signs;
    /// remembered on this device. Without it, the one remembered is used, or
    /// else the profile name of the GitHub account, or the email address of
    /// the Google account.
    #[arg(long, value_name = "NAME", conflicts_with = "stop")]
    pub display_name: Option<String>,
    /// Log in and stop a key certified for the account, such as that of a
    /// lost device, so that the issuer certifies it no more; this cannot be
    /// undone. Without a fingerprint, the keys of the account are listed to
    /// choose from. Stopping the key of this device removes it and its
    /// certificate. Nothing gets a certificate.
    // Three cases: no --stop, --stop alone, and --stop with a fingerprint.
    #[allow(clippy::option_option)]
    #[arg(long, value_name = "FINGERPRINT", num_args = 0..=1)]
    pub stop: Option<Option<String>>,
    /// Stop the key without asking to confirm; needed when the input is not
    /// a terminal.
    #[arg(long, requires = "stop")]
    pub yes: bool,
}

/// The provider of the account `inka auth` logs in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LoginProvider {
    /// A GitHub account.
    Github,
    /// A Google account.
    Google,
}

/// A top-level `inka` subcommand.
// Parsed once for each run of the program: the size of `Review`, which has
// a flag for each form and each decision, costs nothing worth a box.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a new project: a manifest, a values file, and a starter
    /// argument that `inka check` accepts as it stands.
    Init {
        /// Directory to initialise, created if missing; defaults to the
        /// current directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// The project name; defaults to the directory's name.
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        name: Option<String>,
        /// The phases in order, comma-separated; the first is the current
        /// one. They are declared in a policy file, which is to be accepted
        /// with `inka review --policy`. Without the flag the project has no
        /// phases and no policy: every target needs one acceptance from
        /// anyone.
        #[arg(long, value_delimiter = ',', num_args = 1..)]
        phases: Vec<String>,
    },
    /// Log in with GitHub, or Google with --provider google, and receive a
    /// certificate for this device's key, so that `inka review` and `inka
    /// serve` write signed records. The key is made when the device has
    /// none, or when its key was stopped.
    Auth(AuthArgs),
    /// Load a project and report every structural problem in its argument.
    Check {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Also warn of the parts of the policy that hang on one person, each
        /// named member left out in turn, and of the rules on nodes and holds
        /// that no set of reviewers can meet other than by `forbidden`.
        #[arg(long)]
        single_points: bool,
    },
    /// Evaluate the argument: is it currently valid, and if not, why not.
    Eval {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Write the evaluation as JSON instead of the human summary.
        #[arg(long)]
        json: bool,
        /// List only the nodes that carry this tag and the holds recorded on
        /// nodes that carried it; several are needed together. The count
        /// and the exit code stay those of the whole argument.
        #[arg(long = "tag", value_name = "TAG", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        tags: Vec<String>,
        /// Check the records of every commit after this one up to HEAD
        /// against its parents first, and stop when one of them removed a
        /// record line. The commit is an ancestor of HEAD, named as git
        /// names one.
        #[arg(long, value_name = "COMMIT", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        since: Option<String>,
        /// List each record the filters of the policy leave out, with the
        /// rule and the filters it does not pass, instead of only how many.
        #[arg(long, conflicts_with = "signed_by")]
        verbose: bool,
        /// Evaluate nothing: list the records signed by the key with this
        /// fingerprint (`SHA256:…`, the `key_id` of a record), each with the
        /// commit that added it.
        #[arg(long, value_name = "FINGERPRINT", value_parser = fingerprint, conflicts_with_all = ["tags", "since"])]
        signed_by: Option<String>,
        /// With --since, also ask the issuer about each signed record added
        /// since that commit: its certificate must be in the issuer's public
        /// log, its key must not be stopped, and it must be valid now. The
        /// check before a shared branch; it needs the network only when a
        /// signed record was added.
        #[arg(long, requires = "since")]
        online: bool,
    },
    /// Review the targets: list the queue, walk it interactively, record
    /// one decision on one target, or sign unsigned holds again. With
    /// --policy, review the parts of the policy in the same three forms.
    #[command(group = ArgGroup::new("decision").args([
        "accept", "resolved", "hold", "abstain", "dismiss", "release", "reattach",
    ]))]
    #[command(group = ArgGroup::new("abstained").args(["target", "on"]))]
    #[command(group = ArgGroup::new("reserved").args(["accept", "resolved", "dismiss"]).multiple(true))]
    Review {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Who is reviewing; records append to `records/<reviewer>.jsonl`.
        /// Required unless this device has a valid certificate, whose
        /// reviewer signs every record and which this may only repeat; with
        /// --list, which records nothing, it may name another reviewer, whose
        /// queue is then shown unsigned.
        #[arg(long = "as", value_name = "REVIEWER")]
        approver: Option<String>,
        /// Show the review queue and exit.
        #[arg(long, conflicts_with_all = ["target", "decision", "on", "to", "comment"])]
        list: bool,
        /// Walk every target, those already judged among them, instead of
        /// only those that still take a decision.
        #[arg(long, conflicts_with_all = ["list", "target", "decision", "on", "to", "comment"])]
        all: bool,
        /// Offer each unsigned hold that its signed releases do not end under
        /// the policy, one at a time, to be signed again: a signed hold that
        /// says the same is
        /// appended under the reviewer of the certificate on this device,
        /// which this needs, and the unsigned one is left as it is.
        #[arg(long, conflicts_with_all = ["list", "all", "tags", "target", "decision", "on", "to", "comment"])]
        sign_holds: bool,
        /// List and walk only the targets that carry this tag and the holds
        /// recorded on nodes that carried it; several are needed together.
        /// What remains to review stays that of the whole argument.
        #[arg(long = "tag", value_name = "TAG", conflicts_with_all = ["target", "decision", "on", "to", "comment"], value_parser = clap::builder::NonEmptyStringValueParser::new())]
        tags: Vec<String>,
        /// List each record the filters of the policy leave out, with the
        /// rule and the filters it does not pass, instead of only how many.
        #[arg(long, conflicts_with_all = ["sign_holds", "target", "decision", "on", "to", "comment"])]
        verbose: bool,
        /// List and walk only the targets in this review state:
        /// not-accepted, changed, accepted-by-others, on-hold or blocked.
        /// Several are joined by "or". What remains to review stays that of
        /// the whole argument.
        #[arg(long = "state", value_name = "STATE", conflicts_with_all = ["sign_holds", "target", "decision", "on", "to", "comment"], value_parser = clap::value_parser!(inka_core::queue::StateFilter))]
        states: Vec<inka_core::queue::StateFilter>,
        /// List and walk only the targets in this namespace or one under it;
        /// `::` is the root alone. Several are joined by "or". What remains
        /// to review stays that of the whole argument.
        #[arg(long = "namespace", value_name = "NAMESPACE", conflicts_with_all = ["sign_holds", "target", "decision", "on", "to", "comment"], value_parser = clap::builder::NonEmptyStringValueParser::new())]
        namespaces: Vec<String>,
        /// The order targets are listed in within each state, and walked in:
        /// leaves-up (the default), roots-down, file or id.
        #[arg(long, value_name = "ORDER", default_value = "leaves-up", conflicts_with_all = ["sign_holds", "target", "decision", "on", "to", "comment"], value_parser = clap::value_parser!(inka_core::queue::QueueOrder))]
        order: inka_core::queue::QueueOrder,
        /// Review the parts of the policy instead of the nodes: with
        /// --list, the parts that changed against the version replaced;
        /// with a part and the flag of a decision, one record on that
        /// part; with neither, the parts one at a time on a terminal. A
        /// part is named as a record names it: `role:<name>`, `phases`,
        /// `current`, `list` or `rule:<heading>`.
        #[arg(long, conflicts_with_all = ["sign_holds", "tags", "states", "namespaces", "order", "resolved", "dismiss", "reattach", "to", "until"])]
        policy: bool,
        /// The version of the policy the one in the file replaces, which
        /// every record on a part names: `none` for a first version or a
        /// restart, or the hash of a formal version, in full or by the
        /// first 8 or more of its digits. Without it, the one version the
        /// store puts forward is taken, when there is one.
        #[arg(long, value_name = "VERSION", requires = "policy", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        replaces: Option<String>,
        /// With --policy, ask GitHub for the name of each account a member
        /// of a role shown is written as with `id(github:<number>)`, beside
        /// the names the signed records carry for it. Without it nothing is
        /// asked. It goes with the forms that show the parts: --list, and
        /// the parts one at a time.
        #[arg(long, requires = "policy", conflicts_with_all = ["target", "decision", "on", "comment"])]
        online: bool,
        #[command(flatten)]
        decision: ReviewFlags,
    },
    /// Rewrite every argument file in the canonical layout, and give the
    /// record files LF line endings.
    Fmt {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Write nothing; list every file that would change and fail if
        /// there is one.
        #[arg(long)]
        check: bool,
    },
    /// Tools for a policy file (`.inkapolicy`) on its own.
    Policy {
        #[command(subcommand)]
        command: PolicyCommand,
    },
    /// List the terms, figures and tables of the argument, each with the
    /// nodes that refer to it.
    Items {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// List only the items of this kind: `term`, `figure` or `table`.
        /// Given several times, the items of any of them.
        #[arg(long = "kind", value_name = "KIND", value_parser = item_kind)]
        kinds: Vec<inka_core::view::ItemKind>,
        /// List only the items that carry this tag; several are needed
        /// together.
        #[arg(long = "tag", value_name = "TAG", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        tags: Vec<String>,
        /// Write the listing as JSON instead of the lines for a person.
        #[arg(long)]
        json: bool,
    },
    /// Write the argument to standard output as cytoscape `elements` JSON.
    Export {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Serve the Web UI for a project: read-only, or recording decisions
    /// when started with --as.
    Serve {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Address to listen on. Loopback by default: an argument under review
        /// is not published to the network unless that is asked for.
        #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
        host: IpAddr,
        /// Port to listen on; 0 lets the operating system choose one.
        #[arg(long, default_value_t = 8080)]
        port: u16,
        /// Directory holding a built viewer bundle to serve instead of the one
        /// embedded in this binary.
        #[arg(long)]
        assets: Option<PathBuf>,
        /// Record decisions made in the browser as this reviewer, appending to
        /// `records/<reviewer>.jsonl`. A recording server listens on a
        /// loopback address only. When this device has a valid certificate,
        /// every record is signed, this may only name the certificate's
        /// reviewer, and a server on a loopback address started without it
        /// records as that reviewer. Otherwise, without it the server is
        /// read-only.
        #[arg(long = "as", value_name = "REVIEWER", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        approver: Option<String>,
    },
}

/// The subcommands of `inka policy`.
#[derive(Debug, Subcommand)]
pub enum PolicyCommand {
    /// Print the canonical form of a policy file: comments kept, the order of
    /// lists without meaning sorted, defaults written out.
    Canon {
        /// The policy file.
        file: PathBuf,
        /// Print the hash of the version and of each part instead.
        #[arg(long)]
        hashes: bool,
    },
    /// Rewrite the names in the roles of a project's policy as accounts,
    /// `id(<provider>:<number>)`, keeping each name as a comment. The number
    /// is that of the certificate of a record signed under the name. Only
    /// the policy file is written: the roles converted must be accepted
    /// again (`inka review --policy`) before the version is formal.
    Accounts {
        /// The roles to convert. Every role when none is given.
        #[arg(value_name = "ROLE", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        roles: Vec<String>,
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Ask GitHub for the account of each GitHub name: a name without a
        /// signed record is converted from the answer, and one whose record
        /// names another account is left. Without it nothing is asked.
        #[arg(long)]
        online: bool,
    },
}

/// When output should be coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    /// Colour when the stream written to is a terminal and `NO_COLOR` is
    /// unset.
    Auto,
    /// Always colour, even when the output is redirected or piped.
    Always,
    /// Never colour.
    Never,
}

impl ColorChoice {
    /// Resolves the final colouring decision from this choice, whether a
    /// `NO_COLOR` override is present, and whether the target stream is a
    /// terminal.
    ///
    /// An explicit `always`/`never` wins outright; `auto` honours `NO_COLOR`
    /// first and then the terminal check.
    #[must_use]
    pub fn resolve(self, no_color: bool, is_terminal: bool) -> bool {
        match self {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => !no_color && is_terminal,
        }
    }
}

/// The arguments of `inka review` that record one decision.
// One flag for each decision, as they are typed.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, clap::Args)]
pub struct ReviewFlags {
    /// One block id to record a decision on, with the flag of the
    /// decision.
    #[arg(requires = "decision", conflicts_with_all = ["release", "reattach"])]
    pub target: Option<String>,
    /// Record an accept of the target, a node of the pro side.
    #[arg(long, requires = "target")]
    pub accept: bool,
    /// Record a resolved on the target, a node of the con side.
    #[arg(long, requires = "target")]
    pub resolved: bool,
    /// Place a hold on the target; it must say why, with
    /// --comment.
    #[arg(long, requires = "target")]
    pub hold: bool,
    /// Dismiss the target, a bind of the con side whose evidence
    /// is not imported, because the evidence cannot be gathered; it must
    /// say why, with --comment.
    #[arg(long, requires = "target")]
    pub dismiss: bool,
    /// Record that no judgement is made, on the target or,
    /// with --on, on a hold.
    #[arg(long, requires = "abstained")]
    pub abstain: bool,
    /// The hold an --abstain is on: the identifier of its record, or the
    /// first 8 or more of its digits.
    #[arg(long, value_name = "HOLD", requires = "abstain", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub on: Option<String>,
    /// Release a hold, named by the identifier of its record or
    /// the first 8 or more of its digits; it must say why, with
    /// --comment.
    #[arg(long, value_name = "HOLD", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub release: Option<String>,
    /// Place a hold that fails the overall result on the node
    /// --to names, and release the old one.
    #[arg(long, value_name = "HOLD", requires = "to", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub reattach: Option<String>,
    /// The block id a --reattach places the hold on.
    #[arg(long, value_name = "NODE", requires = "reattach", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub to: Option<String>,
    /// The comment the record carries; required by the rules for a hold
    /// and a release.
    #[arg(long, requires = "decision", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub comment: Option<String>,
    /// The phase an --accept, a --resolved or a --dismiss is given until:
    /// once the project is past it the record no longer counts. One of the
    /// phases of the policy, the current one or a later one.
    #[arg(long, value_name = "PHASE", requires = "reserved", conflicts_with_all = ["hold", "abstain", "on", "release", "reattach", "to"], value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub until: Option<String>,
}

impl ReviewFlags {
    /// The decision the flags ask for; `None` when they ask for none, which
    /// is the queue or the interactive walk.
    ///
    /// What clap requires of the flags is relied on here: a target comes
    /// with one flag of a decision, `--abstain` with a target or `--on`, and
    /// `--reattach` with `--to`.
    #[must_use]
    pub fn decision(self) -> Option<crate::review::Decision> {
        use crate::review::Decision;

        let comment = self.comment;
        let until = self.until;
        if let Some(hold) = self.release {
            return Some(Decision::Release { hold, comment });
        }
        if let Some(hold) = self.reattach {
            let to = self.to.expect("clap makes --reattach require --to");
            return Some(Decision::Reattach { hold, to, comment });
        }
        if let Some(hold) = self.on {
            return Some(Decision::AbstainOn { hold, comment });
        }
        let target = self.target?;
        Some(if self.accept {
            Decision::Accept {
                target,
                comment,
                until,
            }
        } else if self.resolved {
            Decision::Resolved {
                target,
                comment,
                until,
            }
        } else if self.hold {
            Decision::Hold { target, comment }
        } else if self.abstain {
            Decision::Abstain { target, comment }
        } else if self.dismiss {
            Decision::Dismiss {
                target,
                comment,
                until,
            }
        } else {
            unreachable!("clap makes a target require the flag of a decision")
        })
    }
}

/// The fingerprint of a key as `--signed-by` takes it: the SHA-256 one, as
/// OpenSSH spells it and as a record's `key_id` holds it.
fn fingerprint(given: &str) -> Result<String, String> {
    match given.parse::<ssh_key::Fingerprint>() {
        Ok(fingerprint) if fingerprint.algorithm() == ssh_key::HashAlg::Sha256 => {
            Ok(fingerprint.to_string())
        }
        _ => Err(
            "expected the SHA-256 fingerprint of a key, `SHA256:` and 43 characters of \
                  base64, as a record's `key_id` holds it"
                .to_owned(),
        ),
    }
}

/// A kind of item as `--kind` takes it.
fn item_kind(given: &str) -> Result<inka_core::view::ItemKind, String> {
    use inka_core::view::ItemKind;
    [ItemKind::Term, ItemKind::Figure, ItemKind::Table]
        .into_iter()
        .find(|kind| kind.name() == given)
        .ok_or_else(|| "expected `term`, `figure` or `table`".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_by_takes_a_sha256_fingerprint_and_goes_with_json_alone() {
        let fingerprint = "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8";

        // Act / Assert: taken alone and with `--json`.
        for rest in [vec![], vec!["--json"]] {
            let mut args = vec!["inka", "eval", "--signed-by", fingerprint];
            args.extend(rest.iter().copied());
            let parsed = Cli::try_parse_from(&args).expect("it parses");
            assert!(
                matches!(&parsed.command, Command::Eval { signed_by: Some(given), .. } if given == fingerprint),
                "{parsed:?}"
            );
        }

        // Act / Assert: what is not such a fingerprint is refused.
        for given in [
            "nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8",
            "SHA256:",
            "SHA256:not base64!",
            "MD5:00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff",
            "SHA512:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8",
        ] {
            let error = Cli::try_parse_from(["inka", "eval", "--signed-by", given])
                .expect_err("the fingerprint is refused");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ValueValidation,
                "{given}"
            );
        }

        // Act / Assert: with `--since` or `--tag` it is a usage error.
        for rest in [vec!["--since", "main"], vec!["--tag", "mass"]] {
            let mut args = vec!["inka", "eval", "--signed-by", fingerprint];
            args.extend(rest.iter().copied());
            let error = Cli::try_parse_from(&args).expect_err("the flags do not go together");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{args:?}"
            );
        }
    }

    #[test]
    fn verbose_goes_with_neither_signing_mode() {
        // Control: `--verbose` is taken by both commands on its own.
        for args in [
            vec!["inka", "eval", "--verbose"],
            vec!["inka", "review", "--as", "alice", "--list", "--verbose"],
        ] {
            let parsed = Cli::try_parse_from(&args);
            assert!(parsed.is_ok(), "{args:?}: {parsed:?}");
        }

        // Act / Assert: with the check of the signatures of one key, or with
        // the signing of the holds, it is a usage error, in either order.
        let fingerprint = "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8";
        for args in [
            vec!["inka", "eval", "--verbose", "--signed-by", fingerprint],
            vec!["inka", "eval", "--signed-by", fingerprint, "--verbose"],
            vec![
                "inka",
                "review",
                "--as",
                "alice",
                "--verbose",
                "--sign-holds",
            ],
            vec![
                "inka",
                "review",
                "--as",
                "alice",
                "--sign-holds",
                "--verbose",
            ],
        ] {
            let error = Cli::try_parse_from(&args).expect_err("the flags do not go together");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{args:?}"
            );
        }
    }

    #[test]
    fn always_and_never_ignore_the_environment() {
        // Arrange & Act & Assert: the explicit choices are unconditional.
        assert!(ColorChoice::Always.resolve(true, false));
        assert!(!ColorChoice::Never.resolve(false, true));
    }

    #[test]
    fn auto_colours_only_a_terminal_without_no_color() {
        assert!(ColorChoice::Auto.resolve(false, true));
        assert!(!ColorChoice::Auto.resolve(true, true)); // NO_COLOR wins
        assert!(!ColorChoice::Auto.resolve(false, false)); // not a terminal
    }

    #[test]
    fn the_flags_of_format_1_and_the_key_id_are_no_arguments_any_more() {
        // Control: what stays is taken.
        for args in [
            vec!["review", "--as", "alice", "leaf", "--accept"],
            vec![
                "review",
                "--as",
                "alice",
                "leaf",
                "--hold",
                "--comment",
                "why",
            ],
            vec!["serve", "--as", "alice"],
        ] {
            let parsed = Cli::try_parse_from(std::iter::once("inka").chain(args.iter().copied()));
            assert!(parsed.is_ok(), "{args:?}: {parsed:?}");
        }

        // What went is an argument clap does not know.
        for args in [
            vec!["review", "--as", "alice", "leaf", "--approve"],
            vec![
                "review",
                "--as",
                "alice",
                "leaf",
                "--decline",
                "--comment",
                "why",
            ],
            vec!["review", "--as", "alice", "--key-id", "key-1"],
            vec!["serve", "--as", "alice", "--key-id", "key-1"],
        ] {
            let error = Cli::try_parse_from(std::iter::once("inka").chain(args.iter().copied()))
                .expect_err("the argument is not taken");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::UnknownArgument,
                "{args:?}"
            );
        }
    }

    #[test]
    fn all_goes_with_the_walk_and_with_nothing_else() {
        // Alone, it asks for the walk of every target.
        let parsed = Cli::try_parse_from(["inka", "review", "--as", "alice", "--all"])
            .expect("`--all` alone parses");
        assert!(matches!(
            parsed.command,
            Command::Review {
                all: true,
                list: false,
                ..
            }
        ));
        let plain = Cli::try_parse_from(["inka", "review", "--as", "alice"]).expect("it parses");
        assert!(matches!(plain.command, Command::Review { all: false, .. }));

        // With the list, or with the flag of a decision, it is refused.
        for rest in [
            vec!["--all", "--list"],
            vec!["--all", "leaf", "--accept"],
            vec!["--all", "--release", "sha256:00"],
            vec!["--all", "--comment", "why"],
        ] {
            let mut args = vec!["inka", "review", "--as", "alice"];
            args.extend(rest.iter().copied());
            let error = Cli::try_parse_from(&args).expect_err("the flags do not go together");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{args:?}"
            );
        }
    }

    #[test]
    fn review_takes_policy_with_a_list_a_decision_on_a_part_or_neither() {
        // Act / Assert: the three forms parse, each with `--replaces`.
        for rest in [
            vec!["--list", "--verbose"],
            vec!["--all"],
            vec!["rule:accept * #power", "--accept"],
            vec!["list", "--hold", "--comment", "why"],
            vec!["--release", "aaaaaaaa", "--comment", "why"],
            vec!["--abstain", "--on", "aaaaaaaa"],
            vec![],
        ] {
            let mut args = vec!["inka", "review", "--policy", "--replaces", "none"];
            args.extend(rest.iter().copied());
            let parsed = Cli::try_parse_from(&args).expect("it parses");
            assert!(
                matches!(
                    &parsed.command,
                    Command::Review { policy: true, replaces: Some(replaces), .. }
                        if replaces == "none"
                ),
                "{args:?}"
            );
        }

        // What is about nodes does not go with it, nor `--replaces`
        // without it.
        for args in [
            vec!["inka", "review", "--policy", "--tag", "power"],
            vec!["inka", "review", "--policy", "--state", "on-hold"],
            vec!["inka", "review", "--policy", "--namespace", "power"],
            vec!["inka", "review", "--policy", "--order", "id"],
            vec!["inka", "review", "--policy", "--sign-holds"],
            vec!["inka", "review", "--policy", "leaf", "--resolved"],
            vec!["inka", "review", "--policy", "leaf", "--dismiss"],
            vec![
                "inka",
                "review",
                "--policy",
                "--reattach",
                "aaaaaaaa",
                "--to",
                "leaf",
            ],
        ] {
            let error = Cli::try_parse_from(&args).expect_err("the flags do not go together");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{args:?}"
            );
        }
        let error = Cli::try_parse_from(["inka", "review", "--list", "--replaces", "none"])
            .expect_err("--replaces needs --policy");
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn review_takes_states_namespaces_and_an_order_for_a_list_or_a_walk() {
        use inka_core::queue::{QueueOrder, StateFilter};

        // Act: several states and namespaces, and an order, on a list.
        let parsed = Cli::try_parse_from([
            "inka",
            "review",
            "--list",
            "--state",
            "on-hold",
            "--state",
            "blocked",
            "--namespace",
            "power",
            "--namespace",
            "::",
            "--order",
            "roots-down",
        ])
        .expect("it parses");

        // Assert
        let Command::Review {
            states,
            namespaces,
            order,
            ..
        } = parsed.command
        else {
            panic!("a review");
        };
        assert_eq!(states, [StateFilter::OnHold, StateFilter::Blocked]);
        assert_eq!(namespaces, ["power", "::"]);
        assert_eq!(order, QueueOrder::RootsDown);

        // Without `--order`, the queue's own order; and the flags go with a walk.
        let Command::Review { order, .. } =
            Cli::try_parse_from(["inka", "review", "--state", "changed"])
                .expect("a walk parses")
                .command
        else {
            panic!("a review");
        };
        assert_eq!(order, QueueOrder::LeavesUp);
    }

    #[test]
    fn review_refuses_an_unknown_state_or_order_and_the_flags_with_a_decision_or_sign_holds() {
        for args in [
            vec!["inka", "review", "--state", "stale"],
            vec!["inka", "review", "--order", "top-down"],
            vec!["inka", "review", "--namespace", ""],
            vec!["inka", "review", "leaf", "--accept", "--state", "on-hold"],
            vec!["inka", "review", "leaf", "--accept", "--namespace", "power"],
            vec!["inka", "review", "leaf", "--accept", "--order", "id"],
            vec!["inka", "review", "--sign-holds", "--state", "on-hold"],
            vec!["inka", "review", "--sign-holds", "--namespace", "power"],
            vec!["inka", "review", "--sign-holds", "--order", "id"],
        ] {
            assert!(Cli::try_parse_from(&args).is_err(), "{args:?}");
        }
    }
}

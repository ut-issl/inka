//! Command-line surface: the `inka` binary and the subcommands it dispatches.
//!
//! Only argument parsing lives here. Each subcommand's behavior is a separate
//! module, so the surface stays a thin description of the command tree.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use clap::{ArgGroup, Parser, Subcommand, ValueEnum};

/// Structured argumentation with accountable approvals.
#[derive(Debug, Parser)]
#[command(name = "inka", version, about)]
pub struct Cli {
    /// When to colour output.
    #[arg(long, value_enum, default_value = "auto", global = true)]
    pub color: ColorChoice,

    #[command(subcommand)]
    pub command: Command,
}

/// A top-level `inka` subcommand.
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
        /// The phases in order, comma-separated; the first is the current one.
        #[arg(long, value_delimiter = ',', num_args = 1.., default_value = "M0")]
        phases: Vec<String>,
    },
    /// Load a project and report every structural problem in its argument.
    Check {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        path: PathBuf,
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
        /// names one; for a project of format 2.
        #[arg(long, value_name = "COMMIT", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        since: Option<String>,
    },
    /// Review approval targets: list the queue, walk it interactively, or
    /// record one decision on one target.
    ///
    /// The flags that record a decision follow the format of the project:
    /// --approve and --decline in a project of format 1, the others in a
    /// project of format 2.
    #[command(group = ArgGroup::new("decision").args([
        "approve", "decline", "accept", "resolved", "hold", "abstain", "dismiss", "release",
        "reattach",
    ]))]
    #[command(group = ArgGroup::new("abstained").args(["target", "on"]))]
    Review {
        /// Project directory holding `inka.toml`; defaults to the current
        /// directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Who is reviewing; records append to `approvals/<approver>.jsonl`.
        #[arg(long = "as", value_name = "APPROVER")]
        approver: String,
        /// The key id records name; defaults to the approver name.
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        key_id: Option<String>,
        /// Show the review queue and exit.
        #[arg(long, conflicts_with_all = ["target", "decision", "on", "to", "comment", "key_id"])]
        list: bool,
        /// Format 2: walk every target, those already judged among them,
        /// instead of only those that still take a decision.
        #[arg(long, conflicts_with_all = ["list", "target", "decision", "on", "to", "comment"])]
        all: bool,
        /// List and walk only the targets that carry this tag and the holds
        /// recorded on nodes that carried it; several are needed together.
        /// What remains to review stays that of the whole argument.
        #[arg(long = "tag", value_name = "TAG", conflicts_with_all = ["target", "decision", "on", "to", "comment"], value_parser = clap::builder::NonEmptyStringValueParser::new())]
        tags: Vec<String>,
        #[command(flatten)]
        decision: ReviewFlags,
    },
    /// Rewrite every argument file in the canonical layout, and give the
    /// record files of a project of format 2 LF line endings.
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
        /// Record decisions made in the browser as this approver, appending to
        /// `approvals/<approver>.jsonl`. Without it the server is read-only.
        /// A recording server listens on a loopback address only.
        #[arg(long = "as", value_name = "APPROVER", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        approver: Option<String>,
        /// The key id records name; defaults to the approver name.
        #[arg(long, requires = "approver", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        key_id: Option<String>,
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
    /// Format 1: record an approval of the target.
    #[arg(long, requires = "target")]
    pub approve: bool,
    /// Format 1: record a decline of the target; a comment is mandatory.
    #[arg(long, requires = "target", requires = "comment")]
    pub decline: bool,
    /// Format 2: record an accept of the target, a node of the pro side.
    #[arg(long, requires = "target")]
    pub accept: bool,
    /// Format 2: record a resolved on the target, a node of the con side.
    #[arg(long, requires = "target")]
    pub resolved: bool,
    /// Format 2: place a hold on the target; it must say why, with
    /// --comment.
    #[arg(long, requires = "target")]
    pub hold: bool,
    /// Format 2: dismiss the target, a bind of the con side whose evidence
    /// is not imported, because the evidence cannot be gathered; it must
    /// say why, with --comment.
    #[arg(long, requires = "target")]
    pub dismiss: bool,
    /// Format 2: record that no judgement is made, on the target or,
    /// with --on, on a hold.
    #[arg(long, requires = "abstained")]
    pub abstain: bool,
    /// The hold an --abstain is on: the identifier of its record, or the
    /// first 8 or more of its digits.
    #[arg(long, value_name = "HOLD", requires = "abstain", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub on: Option<String>,
    /// Format 2: release a hold, named by the identifier of its record or
    /// the first 8 or more of its digits; it must say why, with
    /// --comment.
    #[arg(long, value_name = "HOLD", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub release: Option<String>,
    /// Format 2: place a hold that fails the overall result on the node
    /// --to names, and release the old one.
    #[arg(long, value_name = "HOLD", requires = "to", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub reattach: Option<String>,
    /// The block id a --reattach places the hold on.
    #[arg(long, value_name = "NODE", requires = "reattach", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub to: Option<String>,
    /// The comment the record carries; required by --decline, and by the
    /// rules for a hold and a release.
    #[arg(long, requires = "decision", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub comment: Option<String>,
}

impl ReviewFlags {
    /// The decision the flags ask for; `None` when they ask for none, which
    /// is the queue or the interactive walk.
    ///
    /// What clap requires of the flags is relied on here: a target comes
    /// with one flag of a decision, `--decline` with a comment, `--abstain`
    /// with a target or `--on`, and `--reattach` with `--to`.
    #[must_use]
    pub fn decision(self) -> Option<crate::review::Decision> {
        use crate::review::Decision;

        let comment = self.comment;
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
        Some(if self.approve {
            Decision::Approve { target, comment }
        } else if self.decline {
            Decision::Decline {
                target,
                comment: comment.expect("clap makes --decline require --comment"),
            }
        } else if self.accept {
            Decision::Accept { target, comment }
        } else if self.resolved {
            Decision::Resolved { target, comment }
        } else if self.hold {
            Decision::Hold { target, comment }
        } else if self.abstain {
            Decision::Abstain { target, comment }
        } else if self.dismiss {
            Decision::Dismiss { target, comment }
        } else {
            unreachable!("clap makes a target require the flag of a decision")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            vec!["--all", "leaf", "--approve"],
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
}

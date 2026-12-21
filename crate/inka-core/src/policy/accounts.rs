//! Converting the names in a role to accounts
//! (`docs/en/design/policy-language.md` → Names and accounts).
//!
//! A member named by name is held by whoever holds that name; one named by
//! `id(...)` is an account. [`convert`] rewrites the first as the second. It
//! is one function without I/O, so that every front end that offers the
//! conversion writes the same file: the caller reads the records
//! ([`in_records`]), asks the provider for the names [`asked`] gives when it
//! may use the network, and hands both over.
//!
//! The number of a name is that of the certificate of a record signed under
//! it. The provider's number is what such a record is held to, and what a
//! name without a record is converted from. When the two differ, or the
//! records alone name two accounts, the name has passed from one account to
//! another: it is left as it is, with every number.

use std::fmt;

use super::ast::{DeclarationKind, Member, Policy};
use super::count::Counted;
use super::{parse, print};
use crate::identity::Provider;
use crate::record::v2::same_name;
use crate::records::Records;
use crate::source::{self, FileId};

/// An account, as a certificate names it and as `id(...)` writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub provider: Provider,
    /// The account's unchanging number at the provider, in decimal digits.
    pub number: String,
}

impl fmt::Display for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "id({}:{})", self.provider, self.number)
    }
}

/// The accounts the records hold under one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub name: String,
    /// Each account once, in the order the records were read.
    pub accounts: Vec<Account>,
}

/// What the provider answered about one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub name: String,
    /// The number of the account that holds the name now; `None` when the
    /// provider knows no such name.
    pub number: Option<String>,
}

/// Where the number of a converted member came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The certificate of a record signed under the name.
    Records,
    /// The provider's answer, for a name without such a record.
    Provider,
}

/// Why a member was left as a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// No record is signed under the name, and the provider, which gives the
    /// number of a name, was not asked.
    NoRecord,
    /// No record is signed under the name, and its provider gives no number
    /// for a name: Google, for an email address.
    NoRecordAndNotAsked,
    /// No record is signed under the name, and the provider knows no such
    /// name.
    Unknown,
    /// The numbers disagree: the records name more than one account, or an
    /// account other than the one the provider names.
    Disagree {
        /// The accounts of the records signed under the name.
        records: Vec<Account>,
        /// The account the provider names, when it was asked and knows one.
        provider: Option<Account>,
    },
}

/// What became of one member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Converted { account: Account, source: Source },
    Left(Left),
}

/// One member named by name in a role that was to be converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Considered {
    pub role: String,
    /// The name, as the policy writes it.
    pub name: String,
    pub outcome: Outcome,
}

/// The result of [`convert`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The new text of the policy file, laid out as `inka fmt` lays it out;
    /// `None` when no member was converted, and the file is to stay as it
    /// is.
    pub text: Option<String>,
    /// Every member named by name in the roles converted, in the order of
    /// the file.
    pub members: Vec<Considered>,
}

impl Conversion {
    /// The roles in which a member was converted, each once, in the order
    /// of the file: the parts of the policy to accept again.
    #[must_use]
    pub fn changed_roles(&self) -> Vec<&str> {
        let mut roles: Vec<&str> = Vec::new();
        for member in &self.members {
            if matches!(member.outcome, Outcome::Converted { .. })
                && !roles.contains(&member.role.as_str())
            {
                roles.push(&member.role);
            }
        }
        roles
    }

    /// Whether the numbers of a member disagree.
    #[must_use]
    pub fn disagrees(&self) -> bool {
        self.members
            .iter()
            .any(|member| matches!(member.outcome, Outcome::Left(Left::Disagree { .. })))
    }
}

/// Why nothing was converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The policy does not parse.
    Syntax(Vec<source::Error>),
    /// A role to convert that the policy does not declare.
    UnknownRole(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Syntax(_) => f.write_str("the policy does not parse"),
            Error::UnknownRole(role) => write!(f, "the policy declares no role `{role}`"),
        }
    }
}

impl std::error::Error for Error {}

/// The provider of the account a reviewer name is one of: Google for an
/// email address, and GitHub otherwise, whose login names hold no `@`
/// (`docs/en/design/spec.md` → Identity).
#[must_use]
pub fn provider_of(name: &str) -> Provider {
    if name.contains('@') {
        Provider::Google
    } else {
        Provider::GitHub
    }
}

/// The accounts of the signed and verified records under `name`, on nodes
/// and on parts of the policy, each once. Names are compared as the counting
/// compares them ([`same_name`]).
#[must_use]
pub fn accounts_under(records: &Records, name: &str) -> Vec<Account> {
    fn add<R: Counted>(accounts: &mut Vec<Account>, name: &str, records: &[R]) {
        for record in records {
            if !same_name(name, record.reviewer()) {
                continue;
            }
            let Some((provider, number)) = record.account() else {
                continue;
            };
            let Some(provider) = Provider::from_name(provider) else {
                continue;
            };
            let account = Account {
                provider,
                number: number.to_owned(),
            };
            if !accounts.contains(&account) {
                accounts.push(account);
            }
        }
    }
    let mut accounts = Vec::new();
    add(&mut accounts, name, records.on_nodes());
    add(&mut accounts, name, records.on_parts());
    accounts
}

/// The names [`convert`] would consider in `roles` of the policy `text`,
/// every role when none is given: each once, in the order of the file.
///
/// # Errors
///
/// As [`convert`].
pub fn names(file_id: FileId, text: &str, roles: &[String]) -> Result<Vec<String>, Error> {
    let policy = parsed(file_id, text, roles)?;
    let mut names: Vec<String> = Vec::new();
    for (_, name) in members(&policy, roles) {
        if !names.iter().any(|known| same_name(known, name)) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// What the records hold under each of the names [`names`] gives: what
/// [`convert`] takes as `recorded`.
///
/// # Errors
///
/// As [`convert`].
pub fn in_records(
    file_id: FileId,
    text: &str,
    roles: &[String],
    records: &Records,
) -> Result<Vec<Recorded>, Error> {
    Ok(names(file_id, text, roles)?
        .into_iter()
        .map(|name| Recorded {
            accounts: accounts_under(records, &name),
            name,
        })
        .collect())
}

/// The names among those [`names`] gives that a caller which may use the
/// network asks the provider about: those of GitHub, which gives the number
/// of a login name. A Google name is never asked.
///
/// # Errors
///
/// As [`convert`].
pub fn asked(file_id: FileId, text: &str, roles: &[String]) -> Result<Vec<String>, Error> {
    let mut names = names(file_id, text, roles)?;
    names.retain(|name| provider_of(name) == Provider::GitHub);
    Ok(names)
}

/// Rewrites the members named by name in `roles` of the policy `text`,
/// every role when none is given, as `id(...)`.
///
/// `recorded` is what the records hold under each name ([`in_records`]), and
/// `answered` what the provider said of each name it was asked about
/// ([`asked`]): empty when the network was not used. A name is converted
/// from the one account of its records, unless the provider names another;
/// one without a record, from the provider's answer. Any other is left as it
/// is, with the reason, and the rest are converted all the same.
///
/// A converted member keeps its name as a comment, the last line of the
/// comment the member has. Members already written as `id(...)` and the
/// rules are not changed. The text is printed as `inka fmt` prints it.
///
/// # Errors
///
/// Returns the syntax errors of a policy that does not parse, and the first
/// of `roles` the policy does not declare.
pub fn convert(
    file_id: FileId,
    text: &str,
    roles: &[String],
    recorded: &[Recorded],
    answered: &[Answered],
) -> Result<Conversion, Error> {
    let mut policy = parsed(file_id, text, roles)?;
    let mut considered = Vec::new();
    let mut converted = false;
    for declaration in &mut policy.declarations {
        let DeclarationKind::Role(role) = &mut declaration.kind else {
            continue;
        };
        if !chosen(roles, &role.name.value) {
            continue;
        }
        for entry in &mut role.members {
            let Member::Name(name) = &entry.value else {
                continue;
            };
            let name = name.clone();
            let outcome = outcome(&name, recorded, answered);
            if let Outcome::Converted { account, .. } = &outcome {
                entry.value = Member::Account {
                    provider: account.provider.name().to_owned(),
                    number: account.number.clone(),
                };
                entry.comment = Some(match entry.comment.take() {
                    Some(comment) => format!("{comment}\n{name}"),
                    None => name.clone(),
                });
                converted = true;
            }
            considered.push(Considered {
                role: role.name.value.clone(),
                name,
                outcome,
            });
        }
    }
    Ok(Conversion {
        text: converted.then(|| print::policy(&policy, true)),
        members: considered,
    })
}

/// What becomes of the member `name`.
fn outcome(name: &str, recorded: &[Recorded], answered: &[Answered]) -> Outcome {
    let records: &[Account] = recorded
        .iter()
        .find(|known| same_name(&known.name, name))
        .map_or(&[], |known| &known.accounts);
    let provider = provider_of(name);
    // An answer is read for a name the provider is asked about, and for no
    // other.
    let answer = answered
        .iter()
        .find(|answer| provider == Provider::GitHub && same_name(&answer.name, name));
    let named = answer.and_then(|answer| {
        answer.number.as_ref().map(|number| Account {
            provider,
            number: number.clone(),
        })
    });
    match (records, named) {
        ([], Some(account)) => Outcome::Converted {
            account,
            source: Source::Provider,
        },
        ([], None) => Outcome::Left(if provider != Provider::GitHub {
            Left::NoRecordAndNotAsked
        } else if answer.is_some() {
            Left::Unknown
        } else {
            Left::NoRecord
        }),
        ([account], named) if named.as_ref().is_none_or(|named| named == account) => {
            Outcome::Converted {
                account: account.clone(),
                source: Source::Records,
            }
        }
        (records, provider) => Outcome::Left(Left::Disagree {
            records: records.to_vec(),
            provider,
        }),
    }
}

/// The policy `text` parsed, when it declares each of `roles`.
fn parsed(file_id: FileId, text: &str, roles: &[String]) -> Result<Policy, Error> {
    let parse = parse(file_id, text);
    if !parse.errors.is_empty() {
        return Err(Error::Syntax(parse.errors));
    }
    let policy = parse.policy;
    for role in roles {
        let declared = policy.declarations.iter().any(
            |declaration| matches!(&declaration.kind, DeclarationKind::Role(declared) if declared.name.value == *role),
        );
        if !declared {
            return Err(Error::UnknownRole(role.clone()));
        }
    }
    Ok(policy)
}

/// Whether the role `name` is among `roles`: every role is, when none is
/// given.
fn chosen(roles: &[String], name: &str) -> bool {
    roles.is_empty() || roles.iter().any(|role| role == name)
}

/// The members named by name in `roles` of `policy`, each with its role, in
/// the order of the file.
fn members<'a>(
    policy: &'a Policy,
    roles: &'a [String],
) -> impl Iterator<Item = (&'a str, &'a str)> {
    policy
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Role(role) if chosen(roles, &role.name.value) => Some(role),
            _ => None,
        })
        .flat_map(|role| {
            role.members.iter().filter_map(|entry| match &entry.value {
                Member::Name(name) => Some((role.name.value.as_str(), name.as_str())),
                Member::Account { .. } => None,
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> FileId {
        let mut map = crate::source::SourceMap::new();
        map.add_file("project.inkapolicy".into(), String::new())
    }

    fn github(number: &str) -> Account {
        Account {
            provider: Provider::GitHub,
            number: number.to_owned(),
        }
    }

    fn recorded(name: &str, accounts: &[Account]) -> Recorded {
        Recorded {
            name: name.to_owned(),
            accounts: accounts.to_vec(),
        }
    }

    fn answered(name: &str, number: Option<&str>) -> Answered {
        Answered {
            name: name.to_owned(),
            number: number.map(str::to_owned),
        }
    }

    fn roles(names: &[&str]) -> Vec<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    /// The outcome of each member, as `role/name`.
    fn outcomes(conversion: &Conversion) -> Vec<(String, &Outcome)> {
        conversion
            .members
            .iter()
            .map(|member| (format!("{}/{}", member.role, member.name), &member.outcome))
            .collect()
    }

    #[test]
    fn a_name_with_one_account_in_the_records_becomes_that_account_and_keeps_its_name() {
        // Arrange
        let text =
            "role chief { alice, id(github:9) }\naccept policy { require: including(alice) }\n";

        // Act
        let actual = convert(
            file(),
            text,
            &[],
            &[recorded("Alice", &[github("583231")])],
            &[],
        )
        .expect("the policy converts");

        // Assert: the role is rewritten, one member per line since one has a
        // comment; the member written as `id(...)` and the rule are not.
        assert_eq!(
            actual.text.as_deref(),
            Some(
                "role chief {\n    // alice\n    id(github:583231),\n    id(github:9)\n}\n\n\
                 accept policy {\n    require: including(alice)\n}\n"
            )
        );
        assert_eq!(
            outcomes(&actual),
            [(
                "chief/alice".to_owned(),
                &Outcome::Converted {
                    account: github("583231"),
                    source: Source::Records
                }
            )]
        );
        assert_eq!(actual.changed_roles(), ["chief"]);
        assert!(!actual.disagrees());
    }

    #[test]
    fn the_name_is_the_last_line_of_the_comment_the_member_has() {
        // Arrange
        let text = "// The roles.\n\nrole chief {\n    // since 2026\n    \"a@example.com\",\n    bob\n}\n";
        let google = Account {
            provider: Provider::Google,
            number: "1234567890".to_owned(),
        };

        // Act
        let actual = convert(
            file(),
            text,
            &[],
            &[recorded("a@example.com", &[google])],
            &[],
        )
        .expect("the policy converts");

        // Assert
        assert_eq!(
            actual.text.as_deref(),
            Some(
                "// The roles.\n\nrole chief {\n    // since 2026\n    // a@example.com\n    \
                 id(google:1234567890),\n    bob\n}\n"
            )
        );
    }

    #[test]
    fn a_name_without_a_record_is_left_with_the_reason_of_its_provider() {
        // Arrange
        let text = "role chief { alice, \"a@example.com\" }\n";

        // Act: offline, and then with an answer for each, which is read for
        // the GitHub name alone.
        let offline = convert(file(), text, &[], &[], &[]).expect("the policy converts");
        let online = convert(
            file(),
            text,
            &[],
            &[recorded("alice", &[]), recorded("a@example.com", &[])],
            &[
                answered("alice", None),
                answered("a@example.com", Some("5")),
            ],
        )
        .expect("the policy converts");

        // Assert
        assert_eq!(offline.text, None);
        assert_eq!(
            outcomes(&offline),
            [
                ("chief/alice".to_owned(), &Outcome::Left(Left::NoRecord)),
                (
                    "chief/a@example.com".to_owned(),
                    &Outcome::Left(Left::NoRecordAndNotAsked)
                ),
            ]
        );
        assert_eq!(online.text, None);
        assert_eq!(
            outcomes(&online),
            [
                ("chief/alice".to_owned(), &Outcome::Left(Left::Unknown)),
                (
                    "chief/a@example.com".to_owned(),
                    &Outcome::Left(Left::NoRecordAndNotAsked)
                ),
            ]
        );
        assert!(!online.disagrees());
        assert_eq!(online.changed_roles(), [] as [&str; 0]);
    }

    #[test]
    fn the_provider_gives_the_number_of_a_name_without_a_record_and_checks_one_with() {
        // Arrange
        let text = "role chief { alice, bob, carol, dave }\n";
        let records = [
            recorded("bob", &[github("2")]),
            recorded("carol", &[github("3")]),
            recorded("dave", &[github("4")]),
        ];
        let answers = [
            answered("alice", Some("1")),
            answered("BOB", Some("2")),
            answered("carol", Some("33")),
            answered("dave", None),
        ];

        // Act
        let actual = convert(file(), text, &[], &records, &answers).expect("the policy converts");

        // Assert: carol's name has passed to another account, and is left;
        // dave's name is free now, and his records say who he was.
        assert_eq!(
            actual.text.as_deref(),
            Some(
                "role chief {\n    // alice\n    id(github:1),\n    // bob\n    id(github:2),\n    \
                 carol,\n    // dave\n    id(github:4)\n}\n"
            )
        );
        let converted = |number: &str, source| Outcome::Converted {
            account: github(number),
            source,
        };
        assert_eq!(
            outcomes(&actual),
            [
                ("chief/alice".to_owned(), &converted("1", Source::Provider)),
                ("chief/bob".to_owned(), &converted("2", Source::Records)),
                (
                    "chief/carol".to_owned(),
                    &Outcome::Left(Left::Disagree {
                        records: vec![github("3")],
                        provider: Some(github("33")),
                    })
                ),
                ("chief/dave".to_owned(), &converted("4", Source::Records)),
            ]
        );
        assert!(actual.disagrees());
    }

    #[test]
    fn two_accounts_in_the_records_under_one_name_leave_it() {
        // Arrange
        let text = "role chief { alice }\n";

        // Act
        let actual = convert(
            file(),
            text,
            &[],
            &[recorded("alice", &[github("1"), github("2")])],
            &[answered("alice", Some("1"))],
        )
        .expect("the policy converts");

        // Assert
        assert_eq!(actual.text, None);
        assert_eq!(
            outcomes(&actual),
            [(
                "chief/alice".to_owned(),
                &Outcome::Left(Left::Disagree {
                    records: vec![github("1"), github("2")],
                    provider: Some(github("1")),
                })
            )]
        );
        assert!(actual.disagrees());
    }

    #[test]
    fn only_the_roles_named_are_converted_and_an_unknown_one_is_an_error() {
        // Arrange
        let text = "role chief { alice }\nrole lead { alice, bob }\n";
        let records = [recorded("alice", &[github("1")])];

        // Act
        let one =
            convert(file(), text, &roles(&["lead"]), &records, &[]).expect("the policy converts");
        let unknown = convert(file(), text, &roles(&["lead", "crew"]), &records, &[]);
        let broken = convert(file(), "role {", &[], &records, &[]);

        // Assert
        assert_eq!(
            one.text.as_deref(),
            Some(
                "role chief { alice }\n\nrole lead {\n    // alice\n    id(github:1),\n    bob\n}\n"
            )
        );
        assert_eq!(one.changed_roles(), ["lead"]);
        assert_eq!(unknown, Err(Error::UnknownRole("crew".to_owned())));
        assert_eq!(
            unknown.expect_err("an error").to_string(),
            "the policy declares no role `crew`"
        );
        assert!(matches!(broken, Err(Error::Syntax(errors)) if !errors.is_empty()));
    }

    #[test]
    fn the_names_considered_and_those_asked_are_each_given_once() {
        // Arrange
        let text =
            "role chief { alice, \"a@example.com\", id(github:7) }\nrole lead { Alice, bob }\n";

        // Act
        let all = names(file(), text, &[]).expect("the policy parses");
        let asked_all = asked(file(), text, &[]).expect("the policy parses");
        let asked_chief = asked(file(), text, &roles(&["chief"])).expect("the policy parses");

        // Assert
        assert_eq!(all, ["alice", "a@example.com", "bob"]);
        assert_eq!(asked_all, ["alice", "bob"]);
        assert_eq!(asked_chief, ["alice"]);
        assert_eq!(
            asked(file(), text, &roles(&["crew"])),
            Err(Error::UnknownRole("crew".to_owned()))
        );
    }

    #[test]
    fn an_account_is_written_as_the_policy_writes_it() {
        assert_eq!(github("583231").to_string(), "id(github:583231)");
        assert_eq!(provider_of("alice"), Provider::GitHub);
        assert_eq!(provider_of("a@example.com"), Provider::Google);
    }
}

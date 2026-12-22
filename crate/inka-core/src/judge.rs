//! Who made a judgement, and the front end it was made in, as every front
//! end shows it.
//!
//! A person is shown with a symbol: one whose record is signed, and whose
//! signature was verified, as `✓ <display name> <<reviewer>>`, and one whose
//! record is not as `? <reviewer>`. The display name is a label and identifies
//! no one: two reviewers that share one are told apart by the reviewer name
//! beside it. The front end follows: `in the browser`, `in inka serve`,
//! `in inka review`, or `on the command line`, as in
//! `✓ Iwata Taro <iwata> in inka serve` and `? sato on the command line`.
//!
//! The words are made here and nowhere else in Rust; the Web UI builds the
//! same words from the same fields (`web/src/model/wording.ts`).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::counting::same_approver;
use crate::record::v2::{Frontend, Record};

/// Who made a judgement, and the front end it was made in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Judge {
    /// The reviewer name the record was made under: its `approver`.
    pub reviewer: String,
    /// The display name its verified certificate holds; `null` when the
    /// record is not signed, or its signature was not verified. Such a
    /// judgement is shown as not verified.
    pub display_name: Option<String>,
    /// The front end the record was made in, spelled as the record spells
    /// it.
    pub frontend: Frontend,
}

impl Judge {
    /// Who made `record`, and where.
    #[must_use]
    pub fn of(record: &Record) -> Self {
        Self {
            reviewer: record.approver().to_owned(),
            display_name: record
                .signer()
                .map(|signer| signer.display_name().to_owned()),
            frontend: record.frontend(),
        }
    }

    /// The person alone, without the front end: `✓ <display name>
    /// <<reviewer>>` or `? <reviewer>`.
    #[must_use]
    pub fn person(&self) -> String {
        person(&self.reviewer, self.display_name.as_deref())
    }
}

impl fmt::Display for Judge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.person(), made_in(self.frontend))
    }
}

/// A person as every front end shows one: `✓ <display name> <<reviewer>>`
/// when `display_name` is that of a verified certificate, `? <reviewer>`
/// when there is none.
#[must_use]
pub fn person(reviewer: &str, display_name: Option<&str>) -> String {
    match display_name {
        Some(display_name) => format!("✓ {display_name} <{reviewer}>"),
        None => format!("? {reviewer}"),
    }
}

/// Where a judgement was made, as it follows the person.
#[must_use]
pub const fn made_in(frontend: Frontend) -> &'static str {
    match frontend {
        Frontend::Browser => "in the browser",
        Frontend::Serve => "in inka serve",
        Frontend::Review => "in inka review",
        Frontend::ReviewArgs => "on the command line",
    }
}

/// Several judges in one line, as they are listed: separated by `, `.
#[must_use]
pub fn list(judges: &[Judge]) -> String {
    judges
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Who made `records`, which are in stored order, as they are listed: one
/// entry for each approver ([`same_approver`]) and front end, shown as the
/// last of those records has it, sorted by reviewer name, then the signed
/// before the unsigned, then by front end. A signed record and an unsigned one
/// are never of one approver, so a name entered on both is listed twice: once
/// verified, once not.
#[must_use]
pub fn judges_of<'r>(records: impl Iterator<Item = &'r Record>) -> Vec<Judge> {
    let mut last: Vec<&Record> = Vec::new();
    for record in records {
        match last.iter_mut().find(|earlier| {
            earlier.frontend() == record.frontend() && same_approver(earlier, record)
        }) {
            Some(earlier) => *earlier = record,
            None => last.push(record),
        }
    }
    let mut judges: Vec<Judge> = last.into_iter().map(Judge::of).collect();
    judges.sort_by(|one, other| {
        one.reviewer
            .cmp(&other.reviewer)
            .then_with(|| {
                other
                    .display_name
                    .is_some()
                    .cmp(&one.display_name.is_some())
            })
            .then_with(|| one.frontend.cmp(&other.frontend))
    });
    judges
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::graph::Side;
    use crate::record::Target;
    use crate::record::v2::Label;
    use crate::record::v3::NodeFields;
    use crate::view::Mode;

    /// An unsigned hold of `fiat:leaf` by `approver`, made in `frontend`,
    /// saying `comment`.
    fn hold(approver: &str, frontend: Frontend, comment: &str) -> Record {
        Record::new_v3(NodeFields {
            target: Target::new(Mode::Fiat, "leaf").expect("a valid target"),
            view_hash: format!("sha256:{}", "0".repeat(64))
                .parse()
                .expect("a view hash"),
            side: Side::Pro,
            label: Label::Hold,
            comment: Some(comment.to_owned()),
            re: None,
            ancestors: Vec::new(),
            tags: Vec::new(),
            reviewer: approver.to_owned(),
            timestamp: "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
            phase: Some("M1".to_owned()),
            until: None,
            policy_hash: None,
            frontend,
            signature: None,
        })
        .expect("a valid record")
    }

    #[test]
    fn one_reviewer_is_listed_once_for_each_front_end_in_the_declared_order() {
        // Arrange: one reviewer's records through every front end, given in
        // the reverse of the declared order, each front end twice.
        let records: Vec<Record> = [
            Frontend::ReviewArgs,
            Frontend::Review,
            Frontend::Serve,
            Frontend::Browser,
        ]
        .into_iter()
        .flat_map(|frontend| {
            [
                hold("sato", frontend, "once"),
                hold("sato", frontend, "again"),
            ]
        })
        .collect();

        // Act
        let judges = judges_of(records.iter());

        // Assert: every front end survives, the repeats within one collapse,
        // and they come in the order `Frontend` declares.
        assert_eq!(
            judges,
            [
                judge("sato", None, Frontend::Browser),
                judge("sato", None, Frontend::Serve),
                judge("sato", None, Frontend::Review),
                judge("sato", None, Frontend::ReviewArgs),
            ]
        );
    }

    fn judge(reviewer: &str, display_name: Option<&str>, frontend: Frontend) -> Judge {
        Judge {
            reviewer: reviewer.to_owned(),
            display_name: display_name.map(str::to_owned),
            frontend,
        }
    }

    #[test]
    fn a_signed_judgement_reads_with_its_display_name_and_reviewer() {
        let shown = judge("iwata", Some("Iwata Taro"), Frontend::Serve).to_string();

        assert_eq!(shown, "✓ Iwata Taro <iwata> in inka serve");
    }

    #[test]
    fn an_unsigned_judgement_reads_as_not_verified() {
        let shown = judge("sato", None, Frontend::ReviewArgs).to_string();

        assert_eq!(shown, "? sato on the command line");
    }

    #[test]
    fn each_front_end_has_its_words() {
        let shown: Vec<String> = [
            Frontend::Browser,
            Frontend::Serve,
            Frontend::Review,
            Frontend::ReviewArgs,
        ]
        .into_iter()
        .map(|frontend| judge("abe", None, frontend).to_string())
        .collect();

        assert_eq!(
            shown,
            [
                "? abe in the browser",
                "? abe in inka serve",
                "? abe in inka review",
                "? abe on the command line",
            ]
        );
    }

    #[test]
    fn two_reviewers_with_one_display_name_are_told_apart_by_the_reviewer_name() {
        let one = judge("iwata", Some("Iwata Taro"), Frontend::Review);
        let other = judge("iwata2", Some("Iwata Taro"), Frontend::Review);

        assert_ne!(one.to_string(), other.to_string());
        assert_eq!(
            list(&[one, other]),
            "✓ Iwata Taro <iwata> in inka review, ✓ Iwata Taro <iwata2> in inka review"
        );
    }

    #[test]
    fn the_person_alone_leaves_out_the_front_end() {
        assert_eq!(
            judge("iwata", Some("Iwata Taro"), Frontend::Serve).person(),
            "✓ Iwata Taro <iwata>"
        );
        assert_eq!(judge("sato", None, Frontend::Serve).person(), "? sato");
    }
}

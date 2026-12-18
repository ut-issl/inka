//! Signing an unsigned hold again: which holds a person with a certificate
//! is offered to take over as signed ones (`spec.md`, Identity, Signing
//! again).
//!
//! A hold is offered when it is unsigned and its effective releases
//! ([`effective_release`]) do not end it under the policy, unless the same
//! person has already signed it again ([`signs_again`]). A hold released
//! only in part, or only by someone the `release` rules do not let end it,
//! is still offered. Acceptances, resolveds, dismissals, releases and
//! abstains are never offered: an acceptance is given afresh on the local
//! view.
//!
//! Signing it again appends a signed hold that says what the unsigned one
//! says — the same `target`, `view_hash`, `side`, `comment`, `ancestors` and
//! `tags` — and leaves the unsigned one as it is. That is
//! [`crate::recording::Operation::SignAgain`], which asks here whether the
//! hold may be signed again.

use crate::counting::{HoldRuling, Reviewing};
use crate::identity::Signer;
use crate::record::v2::{Label, Record};

/// Whether `release` is an effective release of `hold`: a signed release
/// that refers to it. Whether the effective releases of a hold settle it,
/// so that it is not offered to be signed again, is for the policy: they
/// must end it as the counting ends a hold ([`HoldRuling::ends`]), so a
/// signed release the filters of the `release` rules leave out, or from
/// someone they do not let release `hold`, settles nothing.
///
/// An unsigned release is never effective, even where unsigned records
/// count: it may have been recorded freely while a name was all that was
/// needed.
#[must_use]
pub fn effective_release(release: &Record, hold: &Record) -> bool {
    release.label() == Label::Release
        && release.re() == Some(hold.id())
        && release.signature().is_some()
        && release.signer().is_some()
}

/// Whether `again` is `hold` signed again by `signer`: a signed hold of
/// the same reviewer, by the rule of [`crate::counting::same_approver`],
/// that says what `hold` says — the same `target`, `view_hash`, `side`,
/// `comment`, `ancestors` and `tags`.
#[must_use]
pub fn signs_again(again: &Record, hold: &Record, signer: &Signer) -> bool {
    again.label() == Label::Hold
        && Reviewing::signed(signer).owns(again)
        && again.target() == hold.target()
        && again.view_hash() == hold.view_hash()
        && again.side() == hold.side()
        && again.comment() == hold.comment()
        && again.ancestors() == hold.ancestors()
        && again.tags() == hold.tags()
}

/// Why a record is not offered to `signer` to be signed again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotOffered {
    /// It is not a hold.
    NotAHold,
    /// It is signed already.
    Signed,
    /// Its effective releases end it.
    Released,
    /// The signer has signed it again already.
    SignedAgain,
}

impl NotOffered {
    /// Why, in the words a refusal gives.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            NotOffered::NotAHold => "it is not a hold",
            NotOffered::Signed => "it is signed already",
            NotOffered::Released => "signed releases end it",
            NotOffered::SignedAgain => "it has been signed again under this certificate already",
        }
    }
}

/// Why `hold`, one of `records`, is not offered to `signer` to be signed
/// again, under the ruling on holds `ruling`; `None` when it is offered.
#[must_use]
pub fn not_offered(
    ruling: &HoldRuling<'_>,
    records: &[Record],
    hold: &Record,
    signer: &Signer,
) -> Option<NotOffered> {
    if hold.label() != Label::Hold {
        return Some(NotOffered::NotAHold);
    }
    if hold.signature().is_some() {
        return Some(NotOffered::Signed);
    }
    let effective: Vec<&Record> = records
        .iter()
        .filter(|release| effective_release(release, hold))
        .collect();
    if ruling.ends(hold, &effective) {
        return Some(NotOffered::Released);
    }
    if records
        .iter()
        .any(|signed| signs_again(signed, hold, signer))
    {
        return Some(NotOffered::SignedAgain);
    }
    None
}

/// The holds of `records` offered to `signer` to be signed again under the
/// ruling on holds `ruling`, in the order of `records`.
#[must_use]
pub fn offered<'r>(
    ruling: &HoldRuling<'_>,
    records: &'r [Record],
    signer: &Signer,
) -> Vec<&'r Record> {
    records
        .iter()
        .filter(|record| not_offered(ruling, records, record, signer).is_none())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::evidence::EvidenceSet;
    use crate::graph::Side;
    use crate::hash::ViewHash;
    use crate::identity::test_issuer;
    use crate::manifest::{Format, PhasesSection};
    use crate::record::Target;
    use crate::record::v2::{Frontend, RecordFields};
    use crate::view::{ArgumentView, Mode};

    /// An argument without nodes, under no policy: any one effective
    /// release settles a hold.
    const EMPTY: ArgumentView = ArgumentView {
        nodes: Vec::new(),
        edges: Vec::new(),
        roots: Vec::new(),
        format: Format::V2,
        declared_at: std::collections::BTreeMap::new(),
    };

    fn offered<'r>(records: &'r [Record], signer: &Signer) -> Vec<&'r Record> {
        let (view, evidence) = (EMPTY, EvidenceSet::default());
        let ruling = HoldRuling::new(
            &view,
            &evidence,
            &PhasesSection::default(),
            None,
            &crate::records::Records::empty(Format::V2),
        )
        .expect("an empty argument is read");
        super::offered(&ruling, records, signer)
    }

    fn not_offered(records: &[Record], hold: &Record, signer: &Signer) -> Option<NotOffered> {
        let (view, evidence) = (EMPTY, EvidenceSet::default());
        let ruling = HoldRuling::new(
            &view,
            &evidence,
            &PhasesSection::default(),
            None,
            &crate::records::Records::empty(Format::V2),
        )
        .expect("an empty argument is read");
        super::not_offered(&ruling, records, hold, signer)
    }

    fn fields(approver: &str, label: Label, comment: Option<&str>, second: u32) -> RecordFields {
        RecordFields {
            target: Target::new(Mode::Fiat, "leaf").expect("a target"),
            view_hash: format!("sha256:{}", "7".repeat(64))
                .parse::<ViewHash>()
                .expect("a hash"),
            side: Side::Pro,
            label,
            comment: comment.map(str::to_owned),
            re: None,
            ancestors: vec![["structure".to_owned(), "branch".to_owned()]],
            tags: vec!["power".to_owned()],
            approver: approver.to_owned(),
            timestamp: format!("2026-12-11T10:00:{second:02}Z")
                .parse()
                .expect("a timestamp"),
            phase: "M1".to_owned(),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        }
    }

    fn unsigned_hold(approver: &str, second: u32) -> Record {
        Record::new(fields(approver, Label::Hold, Some("why"), second)).expect("a record")
    }

    /// A record of `fields`, signed by the reviewer they name with the
    /// account `account`.
    fn signed(fields: RecordFields, account: &str) -> Record {
        test_issuer::signed(fields, account, 3)
    }

    fn release_of(hold: &Record, approver: &str, second: u32) -> RecordFields {
        RecordFields {
            re: Some(hold.id()),
            comment: Some("done".to_owned()),
            ..fields(approver, Label::Release, None, second)
        }
    }

    fn iwata() -> Signer {
        signed(fields("iwata", Label::Abstain, None, 0), "1001")
            .signer()
            .expect("verified")
            .clone()
    }

    #[test]
    fn an_unsigned_hold_with_no_release_or_an_unsigned_one_is_offered() {
        let hold = unsigned_hold("sato", 1);
        let unsigned_release = Record::new(release_of(&hold, "sato", 2)).expect("a record");
        let records = vec![hold.clone(), unsigned_release];
        assert_eq!(offered(&records, &iwata()), vec![&hold]);
    }

    #[test]
    fn a_signed_release_settles_the_hold_it_refers_to() {
        let hold = unsigned_hold("sato", 1);
        let other = unsigned_hold("kato", 2);
        let release = signed(release_of(&hold, "suzuki", 3), "2002");
        assert!(effective_release(&release, &hold));
        assert!(!effective_release(&release, &other));
        let records = vec![hold.clone(), other.clone(), release];
        assert_eq!(
            not_offered(&records, &hold, &iwata()),
            Some(NotOffered::Released)
        );
        assert_eq!(offered(&records, &iwata()), vec![&other]);
    }

    #[test]
    fn a_hold_the_signer_signed_again_is_not_offered_to_them_and_is_to_another() {
        let hold = unsigned_hold("sato", 1);
        let again = signed(fields("iwata", Label::Hold, Some("why"), 2), "1001");
        let records = vec![hold.clone(), again.clone()];
        assert!(signs_again(&again, &hold, &iwata()));
        assert_eq!(
            not_offered(&records, &hold, &iwata()),
            Some(NotOffered::SignedAgain)
        );
        // The signed hold itself is not offered: it is signed.
        assert_eq!(
            not_offered(&records, &again, &iwata()),
            Some(NotOffered::Signed)
        );
        // Another account under the same name is another reviewer.
        let other_account = signed(fields("iwata", Label::Abstain, None, 0), "9999")
            .signer()
            .expect("verified")
            .clone();
        assert_eq!(offered(&records, &other_account), vec![&hold]);
    }

    #[test]
    fn a_signed_hold_that_says_something_else_is_no_signing_again() {
        let hold = unsigned_hold("sato", 1);
        let other_comment = signed(fields("iwata", Label::Hold, Some("other"), 2), "1001");
        let other_tags = signed(
            RecordFields {
                tags: Vec::new(),
                ..fields("iwata", Label::Hold, Some("why"), 3)
            },
            "1001",
        );
        let other_ancestors = signed(
            RecordFields {
                ancestors: Vec::new(),
                ..fields("iwata", Label::Hold, Some("why"), 4)
            },
            "1001",
        );
        let other_target = signed(
            RecordFields {
                target: Target::new(Mode::Fiat, "other").expect("a target"),
                ..fields("iwata", Label::Hold, Some("why"), 5)
            },
            "1001",
        );
        let other_view_hash = signed(
            RecordFields {
                view_hash: format!("sha256:{}", "8".repeat(64))
                    .parse::<ViewHash>()
                    .expect("a hash"),
                ..fields("iwata", Label::Hold, Some("why"), 6)
            },
            "1001",
        );
        let other_side = signed(
            RecordFields {
                side: Side::Con,
                ..fields("iwata", Label::Hold, Some("why"), 7)
            },
            "1001",
        );
        let others = [
            other_comment,
            other_tags,
            other_ancestors,
            other_target,
            other_view_hash,
            other_side,
        ];
        for (index, other) in others.iter().enumerate() {
            assert!(!signs_again(other, &hold, &iwata()), "case {index}");
            // Each on its own leaves the hold offered.
            let records = vec![hold.clone(), other.clone()];
            assert_eq!(offered(&records, &iwata()), vec![&hold], "case {index}");
        }
        let records: Vec<Record> = std::iter::once(hold.clone()).chain(others).collect();
        assert_eq!(offered(&records, &iwata()), vec![&hold]);
    }

    #[test]
    fn nothing_but_an_unsigned_hold_is_ever_offered() {
        let hold = unsigned_hold("sato", 1);
        let records: Vec<Record> = [
            fields("sato", Label::Accept, None, 2),
            RecordFields {
                side: Side::Con,
                ..fields("sato", Label::Resolved, None, 3)
            },
            fields("sato", Label::Abstain, None, 4),
            RecordFields {
                side: Side::Con,
                ..fields("sato", Label::Dismiss, Some("gone"), 5)
            },
            release_of(&hold, "sato", 6),
            RecordFields {
                re: Some(hold.id()),
                ..fields("sato", Label::Abstain, None, 7)
            },
        ]
        .into_iter()
        .map(|fields| Record::new(fields).expect("a record"))
        .collect();
        for record in &records {
            assert_eq!(
                not_offered(&records, record, &iwata()),
                Some(NotOffered::NotAHold),
                "{:?}",
                record.label()
            );
        }
        assert_eq!(offered(&records, &iwata()), Vec::<&Record>::new());
    }
}

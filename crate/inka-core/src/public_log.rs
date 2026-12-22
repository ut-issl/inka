//! The issuer's public log, as `inka eval --online` reads it, and what it
//! says of a signed record now.
//!
//! The log holds one row per certificate the issuer issued and per key the
//! owner of an account stopped, each with the hash of the row before it
//! (`docs/en/design/issuer.md`, The public log). This module holds rows
//! fetched from the issuer to that chain, from the first row, and then
//! tells, for the certificate a record carries, whether it is in the log,
//! whether its key was stopped, and whether it is valid at a given time.
//! No request is made here: the rows are given.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use ssh_key::Certificate;
use ssh_key::encoding::base64::{Base64, Encoding};

use crate::record::v2::{Record, Signature};

/// The `previous_hash` of the first row: 32 zero bytes.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// What a row of the log records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A certificate was issued to the key.
    Certificate,
    /// The owner of the account stopped the key.
    Stop,
}

/// One row of the public log, as `GET /log` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LogRow {
    /// The sequence number: 1 for the first row, one more for each next.
    pub seq: u64,
    /// What the row records. A row of an issuer from before stops were
    /// logged has none, and is a certificate's.
    #[serde(default)]
    pub kind: Option<Kind>,
    /// For a certificate, SHA-256 of the binary certificate, in lowercase
    /// hexadecimal; `null` for a stop.
    pub certificate_hash: Option<String>,
    /// The SHA-256 fingerprint of the key, `SHA256:<base64>`.
    pub key_fingerprint: String,
    /// The UTC day of the row, `YYYY-MM-DD`.
    pub date: String,
    /// The hash of the row before, or [`GENESIS`].
    pub previous_hash: String,
}

impl LogRow {
    /// What the row records, when its fields agree on it: a certificate's
    /// row has a certificate hash of 64 lowercase hexadecimal digits, and a
    /// stop's has none.
    fn kind(&self) -> Option<Kind> {
        match (self.kind, &self.certificate_hash) {
            (Some(Kind::Certificate) | None, Some(hash))
                if hash.len() == 64
                    && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
            {
                Some(Kind::Certificate)
            }
            (Some(Kind::Stop), None) => Some(Kind::Stop),
            _ => None,
        }
    }

    /// The hash of the row, which the next row holds, as the issuer forms
    /// it: SHA-256, in lowercase hexadecimal, of
    /// `<seq>\n<certificate_hash>\n<key_fingerprint>\n<date>\n<previous_hash>\n`,
    /// with `stop` in place of the certificate hash for a stop.
    #[must_use]
    pub fn hash(&self) -> String {
        let second = self.certificate_hash.as_deref().unwrap_or("stop");
        let text = format!(
            "{}\n{}\n{}\n{}\n{}\n",
            self.seq, second, self.key_fingerprint, self.date, self.previous_hash
        );
        hex(&Sha256::digest(text.as_bytes()))
    }
}

/// Why rows read from the issuer are not its public log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Broken {
    /// A row is not the one after the row before it: its number, or the
    /// hash it holds of the row before, is not what that row gives.
    #[error("row {seq} does not follow the row before it")]
    Unchained { seq: u64 },
    /// A row's kind and its certificate hash disagree.
    #[error("row {seq} is neither a certificate's nor a stop's")]
    Malformed { seq: u64 },
}

/// The public log, read whole and held to its chain.
#[derive(Debug, Clone, Default)]
pub struct PublicLog {
    /// The hashes of the certificates the log holds.
    certificates: HashSet<String>,
    /// For each key stopped, the day of its first stop.
    stops: HashMap<String, String>,
}

impl PublicLog {
    /// The log of `rows`, every row of it from the first, in order.
    ///
    /// # Errors
    ///
    /// Returns where the rows break the chain, or a row that is neither a
    /// certificate's nor a stop's.
    pub fn new(rows: &[LogRow]) -> Result<Self, Broken> {
        let mut log = Self::default();
        let mut before: Option<&LogRow> = None;
        for row in rows {
            let (seq, previous) = before.map_or((1, GENESIS.to_owned()), |before| {
                (before.seq + 1, before.hash())
            });
            if row.seq != seq || row.previous_hash != previous {
                return Err(Broken::Unchained { seq: row.seq });
            }
            match (row.kind(), &row.certificate_hash) {
                (Some(Kind::Certificate), Some(hash)) => {
                    log.certificates.insert(hash.clone());
                }
                (Some(Kind::Stop), None) => {
                    log.stops
                        .entry(row.key_fingerprint.clone())
                        .or_insert_with(|| row.date.clone());
                }
                _ => return Err(Broken::Malformed { seq: row.seq }),
            }
            before = Some(row);
        }
        Ok(log)
    }

    /// What the log and the time `now` (Unix seconds) say against the
    /// certificate of `record`, in the order the checks are made: empty
    /// when it is in the log, its key was not stopped and it is valid now,
    /// and for an unsigned record.
    #[must_use]
    pub fn findings(&self, record: &Record, now: u64) -> Vec<Finding> {
        self.findings_of(record.signature(), now)
    }

    /// [`PublicLog::findings`] for the signature of a record of any kind:
    /// on a node, or, in a project of format 3, on a part of the policy.
    #[must_use]
    pub fn findings_of(&self, signature: Option<&Signature>, now: u64) -> Vec<Finding> {
        let Some(signature) = signature else {
            return Vec::new();
        };
        let mut findings = Vec::new();
        if !certificate_hash(&signature.cert).is_some_and(|hash| self.certificates.contains(&hash))
        {
            findings.push(Finding::NotInLog);
        }
        if let Some(date) = self.stops.get(&signature.key_id) {
            findings.push(Finding::Stopped {
                key_id: signature.key_id.clone(),
                date: date.clone(),
            });
        }
        match Certificate::from_openssh(&signature.cert) {
            Ok(certificate) if now < certificate.valid_after() => {
                findings.push(Finding::NotYetValid {
                    valid_after: unix_time(certificate.valid_after()),
                });
            }
            Ok(certificate) if certificate.valid_before() <= now => {
                findings.push(Finding::Expired {
                    valid_before: unix_time(certificate.valid_before()),
                });
            }
            Ok(_) => {}
            // A record whose certificate cannot be read does not load; this
            // is said all the same rather than passed.
            Err(_) => findings.push(Finding::Unreadable),
        }
        findings
    }
}

/// One thing the online check finds against a signed record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// The issuer's public log does not hold the certificate: it was not
    /// issued by the issuer, as one made with a leaked issuer key is not.
    NotInLog,
    /// The key was stopped by the owner of its account, on `date`.
    Stopped { key_id: String, date: String },
    /// The certificate is no longer valid: it ended at `valid_before`.
    Expired { valid_before: String },
    /// The certificate is not valid yet: it starts at `valid_after`.
    NotYetValid { valid_after: String },
    /// The certificate cannot be read.
    Unreadable,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Finding::NotInLog => {
                write!(f, "the certificate is not in the public log of the issuer")
            }
            Finding::Stopped { key_id, date } => {
                write!(f, "the key {key_id} was stopped on {date}")
            }
            Finding::Expired { valid_before } => {
                write!(f, "the certificate expired at {valid_before}")
            }
            Finding::NotYetValid { valid_after } => {
                write!(f, "the certificate is not valid until {valid_after}")
            }
            Finding::Unreadable => write!(f, "the certificate cannot be read"),
        }
    }
}

/// The hash the issuer's log holds of the certificate `line`: SHA-256 of
/// the bytes the base64 of its OpenSSH line decodes to, in lowercase
/// hexadecimal. `None` when `line` is not `<algorithm> <base64>`.
#[must_use]
pub fn certificate_hash(line: &str) -> Option<String> {
    let mut fields = line.split_ascii_whitespace();
    let _algorithm = fields.next()?;
    let blob = Base64::decode_vec(fields.next()?).ok()?;
    Some(hex(&Sha256::digest(&blob)))
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// A Unix time as an RFC 3339 UTC instant, or the number when it is out of
/// that range.
fn unix_time(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
        .map_or_else(|| seconds.to_string(), |instant| instant.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Side;
    use crate::identity::test_issuer::{self, Grant};
    use crate::identity::{Provider, sign};
    use crate::record::v2::{Frontend, Label};
    use crate::record::v3::NodeFields;

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_797_120_000;

    fn fields() -> NodeFields {
        NodeFields {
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
            reviewer: "iwata".to_owned(),
            timestamp: "2026-12-13T00:00:00Z".parse().expect("a timestamp"),
            phase: Some("M0".to_owned()),
            until: None,
            policy_hash: None,
            frontend: Frontend::ReviewArgs,
            signature: None,
        }
    }

    /// A record signed with device key `device` under a certificate valid
    /// from `valid_after` to `valid_before`.
    fn signed(device: u8, valid_after: u64, valid_before: u64) -> Record {
        let key = test_issuer::device_key(device);
        let certificate = Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata",
            valid_after,
            valid_before,
        }
        .issue(key.public_key(), &test_issuer::current());
        sign(fields(), &key, &certificate).expect("the fields make a record")
    }

    fn certificate_row(previous: Option<&LogRow>, record: &Record) -> LogRow {
        let signature = record.signature().expect("signed");
        row(
            previous,
            Some(Kind::Certificate),
            certificate_hash(&signature.cert),
            &signature.key_id,
        )
    }

    fn stop_row(previous: Option<&LogRow>, key_id: &str) -> LogRow {
        row(previous, Some(Kind::Stop), None, key_id)
    }

    fn row(
        previous: Option<&LogRow>,
        kind: Option<Kind>,
        certificate_hash: Option<String>,
        key_fingerprint: &str,
    ) -> LogRow {
        LogRow {
            seq: previous.map_or(1, |row| row.seq + 1),
            kind,
            certificate_hash,
            key_fingerprint: key_fingerprint.to_owned(),
            date: "2026-12-13".to_owned(),
            previous_hash: previous.map_or_else(|| GENESIS.to_owned(), LogRow::hash),
        }
    }

    #[test]
    fn a_row_hashes_as_the_issuer_hashes_it() {
        // The form the issuer hashes a row in (issuer/core/src/log.rs), for a
        // certificate and for a stop after it.
        let first = LogRow {
            seq: 1,
            kind: Some(Kind::Certificate),
            certificate_hash: Some("01".repeat(32)),
            key_fingerprint: "SHA256:key1".to_owned(),
            date: "2025-12-13".to_owned(),
            previous_hash: GENESIS.to_owned(),
        };
        let expected = hex(&Sha256::digest(
            format!(
                "1\n{}\nSHA256:key1\n2025-12-13\n{GENESIS}\n",
                "01".repeat(32)
            )
            .as_bytes(),
        ));
        assert_eq!(first.hash(), expected);
        let stop = stop_row(Some(&first), "SHA256:key1");
        assert_eq!(
            stop.hash(),
            hex(&Sha256::digest(
                format!("2\nstop\nSHA256:key1\n2026-12-13\n{expected}\n").as_bytes()
            ))
        );
        // A row of an issuer from before stops were logged has no kind.
        let read: LogRow = serde_json::from_str(&format!(
            r#"{{"seq":1,"certificate_hash":"{}","key_fingerprint":"SHA256:key1","date":"2025-12-13","previous_hash":"{GENESIS}"}}"#,
            "01".repeat(32)
        ))
        .expect("a row reads");
        assert_eq!(read.kind(), Some(Kind::Certificate));
        assert_eq!(read.hash(), expected);
    }

    #[test]
    fn a_record_in_the_log_and_valid_now_has_no_finding() {
        let record = signed(1, NOW - DAY, NOW + DAY);
        let log = PublicLog::new(&[certificate_row(None, &record)]).expect("chained");
        assert_eq!(log.findings(&record, NOW), Vec::new());
        let unsigned = Record::new_v3(fields()).expect("a record");
        assert_eq!(PublicLog::default().findings(&unsigned, NOW), Vec::new());
    }

    #[test]
    fn each_check_finds_what_it_checks() {
        let expired = signed(1, NOW - 40 * DAY, NOW - 10 * DAY);
        let other = signed(2, NOW - DAY, NOW + DAY);
        let first = certificate_row(None, &expired);
        let stop = stop_row(Some(&first), &expired.signature().expect("signed").key_id);
        let log = PublicLog::new(&[first, stop]).expect("chained");
        assert_eq!(
            log.findings(&expired, NOW),
            vec![
                Finding::Stopped {
                    key_id: expired.signature().expect("signed").key_id.clone(),
                    date: "2026-12-13".to_owned(),
                },
                Finding::Expired {
                    valid_before: "2026-12-03T00:00:00Z".to_owned(),
                },
            ]
        );
        assert_eq!(log.findings(&other, NOW), vec![Finding::NotInLog]);
        let later = signed(2, NOW + DAY, NOW + 2 * DAY);
        let log = PublicLog::new(&[certificate_row(None, &later)]).expect("chained");
        assert_eq!(
            log.findings(&later, NOW),
            vec![Finding::NotYetValid {
                valid_after: "2026-12-14T00:00:00Z".to_owned(),
            }]
        );
        assert_eq!(
            Finding::Expired {
                valid_before: "2026-12-03T00:00:00Z".to_owned()
            }
            .to_string(),
            "the certificate expired at 2026-12-03T00:00:00Z"
        );
    }

    #[test]
    fn a_broken_chain_is_refused() {
        let record = signed(1, NOW - DAY, NOW + DAY);
        let first = certificate_row(None, &record);
        let second = stop_row(Some(&first), "SHA256:key");
        let third = certificate_row(Some(&second), &record);

        let mut changed = second.clone();
        changed.key_fingerprint = "SHA256:another".to_owned();
        assert_eq!(
            PublicLog::new(&[first.clone(), changed, third.clone()]).map(|_| ()),
            Err(Broken::Unchained { seq: 3 })
        );
        assert_eq!(
            PublicLog::new(&[first.clone(), third.clone()]).map(|_| ()),
            Err(Broken::Unchained { seq: 3 })
        );
        assert_eq!(
            PublicLog::new(std::slice::from_ref(&second)).map(|_| ()),
            Err(Broken::Unchained { seq: 2 })
        );
        let mut both = second.clone();
        both.certificate_hash = Some("00".repeat(32));
        assert_eq!(
            PublicLog::new(&[first.clone(), both]).map(|_| ()),
            Err(Broken::Malformed { seq: 2 })
        );
        // A stop relabelled as a certificate, without a hash, would hash the
        // same as the stop.
        let mut relabelled = second.clone();
        relabelled.kind = Some(Kind::Certificate);
        assert_eq!(relabelled.hash(), second.hash());
        assert_eq!(
            PublicLog::new(&[first.clone(), relabelled, third]).map(|_| ()),
            Err(Broken::Malformed { seq: 2 })
        );
        for bad in ["ABCD".to_owned(), "A".repeat(64), "0".repeat(63)] {
            let mut odd = first.clone();
            odd.certificate_hash = Some(bad.clone());
            odd.previous_hash = GENESIS.to_owned();
            assert_eq!(
                PublicLog::new(&[odd]).map(|_| ()),
                Err(Broken::Malformed { seq: 1 }),
                "{bad}"
            );
        }
    }
}

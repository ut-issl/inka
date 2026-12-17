//! The public log: one row per certificate issued and per key stopped, each
//! holding the hash of the row before it, so that a rewrite of the log shows.
//!
//! A row holds exactly the sequence number, its [`Kind`], the hash of the
//! certificate ([`crate::certificate::hash`]) for a certificate, the SHA-256
//! fingerprint of the key, the UTC day and the hash of the previous row
//! ([`LogRow::hash`]; [`GENESIS`] for the first row). Nothing in it points at
//! an account: no account number, reviewer name, display name, email
//! address or provider.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::hex;

/// The `previous_hash` of the first row: 32 zero bytes.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// What a row of the log records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A certificate was issued to the key.
    Certificate,
    /// The owner of the account stopped the key: it is certified no more.
    Stop,
}

/// One row of the public log, as it is stored and as `GET /log` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRow {
    /// The sequence number: 1 for the first row, one more for each next.
    pub seq: u64,
    /// What the row records.
    pub kind: Kind,
    /// For a certificate, SHA-256 of the binary certificate, in lowercase
    /// hexadecimal; `null` for a stop.
    pub certificate_hash: Option<String>,
    /// The SHA-256 fingerprint of the key, `SHA256:<base64>`.
    pub key_fingerprint: String,
    /// The UTC day the certificate was issued or the key stopped,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The [`LogRow::hash`] of the row before, or [`GENESIS`].
    pub previous_hash: String,
}

impl LogRow {
    /// The row after `previous` (or the first, when there is none) for a
    /// certificate of the hash `certificate_hash`, of the key
    /// `key_fingerprint`, issued at `now` (Unix seconds).
    #[must_use]
    pub fn next(
        previous: Option<&LogRow>,
        certificate_hash: String,
        key_fingerprint: String,
        now: u64,
    ) -> Self {
        Self::after(previous, Some(certificate_hash), key_fingerprint, now)
    }

    /// The row after `previous` (or the first, when there is none) for the
    /// stop of the key `key_fingerprint` at `now` (Unix seconds).
    #[must_use]
    pub fn stop(previous: Option<&LogRow>, key_fingerprint: String, now: u64) -> Self {
        Self::after(previous, None, key_fingerprint, now)
    }

    fn after(
        previous: Option<&LogRow>,
        certificate_hash: Option<String>,
        key_fingerprint: String,
        now: u64,
    ) -> Self {
        Self {
            seq: previous.map_or(1, |row| row.seq + 1),
            kind: if certificate_hash.is_some() {
                Kind::Certificate
            } else {
                Kind::Stop
            },
            certificate_hash,
            key_fingerprint,
            date: utc_day(now),
            previous_hash: previous.map_or_else(|| GENESIS.to_owned(), LogRow::hash),
        }
    }

    /// The hash of the row, which the next row holds: SHA-256, in lowercase
    /// hexadecimal, of five lines in order, each written in decimal or as
    /// stored and followed by a line feed:
    ///
    /// ```text
    /// <seq>\n<certificate_hash>\n<key_fingerprint>\n<date>\n<previous_hash>\n
    /// ```
    ///
    /// For a stop, the second line is `stop`, which no certificate hash is:
    /// the kind is covered, and the hash of a certificate's row is what it
    /// was before the log had rows of stops.
    #[must_use]
    pub fn hash(&self) -> String {
        let second = match (self.kind, &self.certificate_hash) {
            (Kind::Certificate, Some(hash)) => hash.as_str(),
            // A certificate's row without a hash is never stored (the table
            // refuses it); it would hash as a stop.
            _ => "stop",
        };
        let text = format!(
            "{}\n{}\n{}\n{}\n{}\n",
            self.seq, second, self.key_fingerprint, self.date, self.previous_hash
        );
        hex::encode(&Sha256::digest(text.as_bytes()))
    }
}

impl LogRow {
    /// Whether the kind and the certificate hash agree: a certificate's row
    /// holds 64 lowercase hexadecimal digits, and a stop's holds none. Only
    /// such a row hashes as what it says it is.
    #[must_use]
    pub fn well_formed(&self) -> bool {
        match (self.kind, &self.certificate_hash) {
            (Kind::Certificate, Some(hash)) => {
                hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            }
            (Kind::Stop, None) => true,
            _ => false,
        }
    }
}

/// Whether `rows`, consecutive rows of the log in order, are chained: each
/// is [`LogRow::well_formed`], holds the hash of the one before it, and the
/// first is the first of the log or is preceded by `previous`.
#[must_use]
pub fn chained(previous: Option<&LogRow>, rows: &[LogRow]) -> bool {
    let mut before = previous.cloned();
    for row in rows {
        if !row.well_formed() {
            return false;
        }
        let expected = before
            .as_ref()
            .map_or((1, GENESIS.to_owned()), |row| (row.seq + 1, row.hash()));
        if (row.seq, row.previous_hash.clone()) != expected {
            return false;
        }
        before = Some(row.clone());
    }
    true
}

/// The UTC day of the Unix time `seconds`, `YYYY-MM-DD`.
#[must_use]
pub fn utc_day(seconds: u64) -> String {
    // Howard Hinnant's `civil_from_days`, for days from 1970-01-01 on.
    let days = seconds / 86_400;
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The Unix time of the start of the UTC day `text`, an RFC 3339
/// `full-date` (`YYYY-MM-DD`) from 1970-01-01 on, as [`utc_day`] writes it.
/// `None` when `text` is not such a day.
#[must_use]
pub fn day_start(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<u64> {
        let part = &bytes[range];
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(part).ok()?.parse().ok()
    };
    let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    if year < 1970 || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    // Howard Hinnant's `days_from_civil`, for days from 1970-01-01 on.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;
    let seconds = days * 86_400;
    // A day past the end of its month, such as 02-30, reads as another day.
    (utc_day(seconds) == text).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use super::{GENESIS, Kind, LogRow, chained, day_start, utc_day};

    #[test]
    fn a_day_reads_back_to_its_start() {
        for seconds in [0, 86_400, 951_782_400, 1_798_761_600, 1_797_120_000] {
            assert_eq!(day_start(&utc_day(seconds)), Some(seconds));
        }
        assert_eq!(day_start("2026-12-13"), Some(1_797_120_000));
        for text in [
            "",
            "2026-12-1",
            "2026-12-13T00:00:00Z",
            "2026/12/13",
            "2026-13-01",
            "2026-00-10",
            "2026-02-29",
            "2026-02-00",
            "1969-12-31",
            "+026-12-13",
        ] {
            assert_eq!(day_start(text), None, "{text}");
        }
    }

    fn row(previous: Option<&LogRow>, n: u8) -> LogRow {
        LogRow::next(
            previous,
            crate::hex::encode(&[n; 32]),
            format!("SHA256:key{n}"),
            1_765_584_000 + u64::from(n),
        )
    }

    #[test]
    fn days_are_utc() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(86_399), "1970-01-01");
        assert_eq!(utc_day(86_400), "1970-01-02");
        assert_eq!(utc_day(951_782_400), "2000-02-29");
        assert_eq!(utc_day(1_798_761_599), "2026-12-31");
        assert_eq!(utc_day(1_798_761_600), "2027-01-01");
    }

    #[test]
    fn rows_chain() {
        let first = row(None, 1);
        assert_eq!(first.seq, 1);
        assert_eq!(first.previous_hash, GENESIS);
        let second = row(Some(&first), 2);
        assert_eq!(second.seq, 2);
        assert_eq!(second.previous_hash, first.hash());
        let third = row(Some(&second), 3);
        assert!(chained(
            None,
            &[first.clone(), second.clone(), third.clone()]
        ));
        assert!(chained(Some(&first), &[second.clone(), third.clone()]));

        let mut rewritten = second.clone();
        rewritten.key_fingerprint = "SHA256:another".to_owned();
        assert!(!chained(None, &[first.clone(), rewritten, third.clone()]));
        assert!(!chained(None, &[first, third]));
    }

    fn sha256(text: &str) -> String {
        use sha2::Digest;
        crate::hex::encode(&sha2::Sha256::digest(text.as_bytes()))
    }

    #[test]
    fn a_stop_chains_and_a_certificate_row_hashes_as_before() {
        let first = row(None, 1);
        // A certificate's row hashes its five fields, nothing of its kind.
        assert_eq!(
            first.hash(),
            sha256(&format!(
                "1\n{}\nSHA256:key1\n{}\n{GENESIS}\n",
                crate::hex::encode(&[1; 32]),
                first.date
            ))
        );
        let stop = LogRow::stop(Some(&first), "SHA256:key1".to_owned(), 1_765_584_100);
        assert_eq!((stop.seq, stop.kind), (2, Kind::Stop));
        assert_eq!(stop.certificate_hash, None);
        assert!(chained(None, &[first.clone(), stop.clone()]));
        assert_eq!(
            stop.hash(),
            sha256(&format!(
                "2\nstop\nSHA256:key1\n{}\n{}\n",
                stop.date,
                first.hash()
            ))
        );
        assert_eq!(
            serde_json::to_value(&stop).expect("serializes"),
            serde_json::json!({
                "seq": 2,
                "kind": "stop",
                "certificate_hash": null,
                "key_fingerprint": "SHA256:key1",
                "date": stop.date,
                "previous_hash": first.hash(),
            })
        );
    }

    #[test]
    fn a_row_whose_kind_and_hash_disagree_breaks_the_chain() {
        let first = row(None, 1);
        let stop = LogRow::stop(Some(&first), "SHA256:key1".to_owned(), 1_765_584_100);
        let after = row(Some(&stop), 3);
        assert!(chained(None, &[first.clone(), stop.clone(), after.clone()]));

        // A stop shown as a certificate without a hash would hash the same.
        let mut relabelled = stop.clone();
        relabelled.kind = Kind::Certificate;
        assert_eq!(relabelled.hash(), stop.hash());
        assert!(!relabelled.well_formed());
        assert!(!chained(None, &[first.clone(), relabelled, after.clone()]));

        let mut with_hash = stop;
        with_hash.certificate_hash = Some(crate::hex::encode(&[2; 32]));
        assert!(!chained(None, &[first.clone(), with_hash]));

        for bad in ["ABCD", &"A".repeat(64), &"0".repeat(63)] {
            let mut odd = first.clone();
            odd.certificate_hash = Some(bad.to_owned());
            assert!(!odd.well_formed(), "{bad}");
        }
    }

    #[test]
    fn the_hash_covers_every_field() {
        let first = row(None, 1);
        let mut changed = first.clone();
        changed.date = "1970-01-01".to_owned();
        assert_ne!(first.hash(), changed.hash());
        assert_eq!(first.hash().len(), 64);
    }
}

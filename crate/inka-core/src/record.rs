//! What every record names, whatever its version: the target it judges and
//! the instant it was written.
//!
//! The records themselves are v3 ([`v3`]), which a project reads and writes;
//! the one on a node is the type of [`v2`]. The v1 records of format 1 and
//! the v2 records of format 2 are no longer read; their golden vectors under
//! `tests/golden/record/v1/` and `tests/golden/record/v2/` stay as they were
//! frozen.

use std::fmt;
use std::str::FromStr;

use serde::{Serialize, Serializer};

use crate::view::Mode;

pub mod v2;
pub mod v3;

/// The node a record judges, spelled `<kind>:<id>`.
///
/// The kind is written down rather than looked up so a record stays legible
/// on its own: renaming or re-moding a block cannot silently re-aim an old
/// acceptance, it just stops matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    kind: Mode,
    id: String,
}

impl Target {
    /// Builds a target from its parts, validating the id.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidTarget`] when `id` is not an identifier
    /// (`[A-Za-z_][A-Za-z0-9_-]*`), optionally namespace-qualified with `::`.
    pub fn new(kind: Mode, id: impl Into<String>) -> Result<Self, InvalidTarget> {
        let id = id.into();
        if !is_reference(&id) {
            return Err(InvalidTarget(format!("{}:{id}", kind_name(kind))));
        }
        Ok(Self { kind, id })
    }

    /// The mode the record believes the target has.
    #[must_use]
    pub fn kind(&self) -> Mode {
        self.kind
    }

    /// The block id, namespace-qualified where the block is.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// Displays as `<kind>:<id>`, the exact spelling the record stores.
impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", kind_name(self.kind), self.id)
    }
}

impl FromStr for Target {
    type Err = InvalidTarget;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidTarget(text.to_owned());
        let (kind, id) = text.split_once(':').ok_or_else(invalid)?;
        let kind = parse_kind(kind).ok_or_else(invalid)?;
        Self::new(kind, id).map_err(|_| invalid())
    }
}

impl Serialize for Target {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A target string that is not `<kind>:<id>` with a known kind and a valid id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("expected a `<kind>:<id>` target with kind objective|structure|bind|fiat, found `{0}`")]
pub struct InvalidTarget(pub String);

/// The spelling of a mode inside a target, matching the DSL keywords.
fn kind_name(kind: Mode) -> &'static str {
    kind.name()
}

fn parse_kind(text: &str) -> Option<Mode> {
    match text {
        "objective" => Some(Mode::Objective),
        "structure" => Some(Mode::Structure),
        "bind" => Some(Mode::Bind),
        "fiat" => Some(Mode::Fiat),
        _ => None,
    }
}

/// One identifier: `[A-Za-z_][A-Za-z0-9_-]*`.
///
/// Mirrors the lexer's identifier grammar; records and the DSL must agree on
/// what an id is, so a grammar change there must be reflected here.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// An identifier, optionally namespace-qualified with `::`.
fn is_reference(text: &str) -> bool {
    !text.is_empty() && text.split("::").all(is_identifier)
}

/// An RFC3339 UTC instant, audit trail only: eval never reads it.
///
/// Only the `YYYY-MM-DDThh:mm:ss(.digits)?Z` spelling is accepted — uppercase
/// `T` and `Z`, no numeric offset — so every stored timestamp reads the same
/// way and none smuggles in a local zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Timestamp(String);

impl Timestamp {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Timestamp {
    type Err = InvalidTimestamp;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if !is_rfc3339_utc(text) {
            return Err(InvalidTimestamp(text.to_owned()));
        }
        Ok(Self(text.to_owned()))
    }
}

/// A timestamp that is not an RFC3339 UTC instant in the stored spelling.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("expected an RFC3339 UTC timestamp like `2026-09-10T08:30:00Z`, found `{0}`")]
pub struct InvalidTimestamp(pub String);

/// Where the digits of `YYYY-MM-DDThh:mm:ss` sit.
const DIGIT_POSITIONS: [usize; 14] = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];

/// Whether `text` is `YYYY-MM-DDThh:mm:ss(.digits)?Z` naming a real instant.
fn is_rfc3339_utc(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes[bytes.len() - 1] != b'Z' {
        return false;
    }

    let separators_placed = bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[16] == b':';
    if !separators_placed || DIGIT_POSITIONS.iter().any(|&i| !bytes[i].is_ascii_digit()) {
        return false;
    }

    let fraction_valid = match &bytes[19..bytes.len() - 1] {
        [] => true,
        [b'.', digits @ ..] => !digits.is_empty() && digits.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !fraction_valid {
        return false;
    }

    let field = |start: usize, end: usize| -> i16 {
        text[start..end].parse().expect("checked ASCII digits")
    };
    let (year, month, day) = (field(0, 4), field(5, 7), field(8, 10));
    let (hour, minute, second) = (field(11, 13), field(14, 16), field(17, 19));
    // The calendar judgement (month ranges, leap years) is delegated to jiff;
    // the spelling rules above stay this module's own. A four-digit year is
    // always inside jiff's civil range, and two-digit fields fit `i8`.
    jiff::civil::Date::new(
        year,
        i8::try_from(month).expect("two digits fit i8"),
        i8::try_from(day).expect("two digits fit i8"),
    )
    .is_ok()
        && hour < 24
        && minute < 60
        // RFC3339 admits a leap second.
        && second <= 60
}

/// A name Windows maps to a device whatever its extension.
///
/// Opening `NUL.jsonl` for append reports success while persisting nothing,
/// which is exactly the silent record loss the record store exists to prevent.
fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        _ => match upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
        {
            Some(digit) => digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()),
            None => false,
        },
    }
}

/// Whether `text` carries a control character the field may not.
///
/// A stored line always escapes them, so they cannot corrupt the jsonl
/// format; they are rejected so a later consumer printing a field to a
/// terminal or a log cannot be fed ANSI escapes or spoofed line breaks.
fn has_forbidden_control(text: &str, allow_line_breaks: bool) -> bool {
    text.chars()
        .any(|c| c.is_control() && !(allow_line_breaks && matches!(c, '\n' | '\t')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_round_trips_through_its_displayed_form() {
        // Arrange
        let original = Target::new(Mode::Bind, "power::margin").expect("a valid target");

        // Act
        let parsed: Target = original.to_string().parse().expect("the spelling parses");

        // Assert
        assert_eq!(parsed, original);
        assert_eq!(original.to_string(), "bind:power::margin");
    }

    #[test]
    fn rejects_a_target_that_is_not_kind_colon_id() {
        for text in [
            "margin",
            "gate:margin",
            "bind:",
            "bind:3margin",
            "bind:power::",
            "bind:power::::margin",
            "Bind:margin",
        ] {
            assert!(text.parse::<Target>().is_err(), "`{text}` should not parse");
        }
    }

    #[test]
    fn accepts_the_stored_timestamp_spelling_only() {
        for text in [
            "2026-09-10T08:30:00Z",
            "2026-09-10T08:30:00.250Z",
            "2024-02-29T23:59:60Z",
        ] {
            assert!(text.parse::<Timestamp>().is_ok(), "`{text}` should parse");
        }
        for text in [
            "2026-09-10 08:30:00Z",
            "2026-09-10T08:30:00",
            "2026-09-10T08:30:00+00:00",
            "2026-09-10t08:30:00z",
            "2026-13-10T08:30:00Z",
            "2026-02-30T08:30:00Z",
            "2023-02-29T08:30:00Z",
            "2026-09-10T24:00:00Z",
            "2026-09-10T08:30:00.Z",
        ] {
            assert!(
                text.parse::<Timestamp>().is_err(),
                "`{text}` should not parse"
            );
        }
    }

    /// The calendar judgement moved to jiff; this pins it, date by date,
    /// against the hand-rolled rules it replaced, so a jiff upgrade cannot
    /// silently shift what a record accepts.
    #[test]
    fn the_calendar_judgement_matches_the_frozen_hand_rolled_rules() {
        fn frozen_is_leap_year(year: u32) -> bool {
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
        }
        fn frozen_days_in_month(year: u32, month: u32) -> u32 {
            match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                _ if frozen_is_leap_year(year) => 29,
                _ => 28,
            }
        }

        // Every century boundary and leap pattern the rules distinguish,
        // plus both ends of the four-digit range.
        for year in [
            0u32, 1, 4, 100, 400, 1896, 1900, 1999, 2000, 2024, 2100, 9999,
        ] {
            for month in 0u32..=13 {
                for day in 0u32..=32 {
                    let text = format!("{year:04}-{month:02}-{day:02}T08:30:00Z");
                    let frozen = (1..=12).contains(&month)
                        && (1..=frozen_days_in_month(year, month)).contains(&day);
                    assert_eq!(
                        text.parse::<Timestamp>().is_ok(),
                        frozen,
                        "`{text}` must be judged as the frozen rules judged it"
                    );
                }
            }
        }
    }
}

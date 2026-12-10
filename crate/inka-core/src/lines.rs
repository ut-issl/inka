//! Two texts compared line by line: what a review shows of a description or
//! a comment that changed since the reviewer approved it.
//!
//! The comparison is made here, once, and every front end shows what it
//! gives: the terminal prints each line under `-`, `+` or neither, and the
//! Web UI draws the same lines. Two texts whose differing parts are too long
//! to compare in bounded memory are not compared, and that is said instead.

use serde::Serialize;

/// The most cells the table of a line difference may have: about eight
/// megabytes. The lines two texts share at their start and at their end
/// take none, so a long text with a short edit is far below it.
const DIFFERENCE_CELLS: usize = 1 << 20;

/// Two texts compared line by line, or why they were not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LineDifference {
    /// Every line of the two, in order: those that stayed, those that are
    /// gone and those that are new.
    Lines { lines: Vec<Line> },
    /// The parts that differ are too long to compare: the number of lines of
    /// each text.
    TooLong { before: u32, now: u32 },
}

/// One line of a [`LineDifference`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Line {
    pub change: LineChange,
    pub text: String,
}

/// What became of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LineChange {
    /// It is in both texts.
    Kept,
    /// It is in the earlier text only.
    Removed,
    /// It is in the later text only.
    Added,
}

/// `before` and `now` compared line by line: the lines they share at the
/// start and at the end are kept, and between them a longest common run of
/// lines is kept and the rest is removed or added. Two texts whose differing
/// parts are too long for that are not compared.
#[must_use]
pub fn line_by_line(before: &str, now: &str) -> LineDifference {
    let all_old: Vec<&str> = before.lines().collect();
    let all_new: Vec<&str> = now.lines().collect();
    // What the two share at the start and at the end needs no table.
    let head = all_old
        .iter()
        .zip(&all_new)
        .take_while(|(old, new)| old == new)
        .count();
    let tail = all_old[head..]
        .iter()
        .rev()
        .zip(all_new[head..].iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    let old = &all_old[head..all_old.len() - tail];
    let new = &all_new[head..all_new.len() - tail];
    if (old.len() + 1).saturating_mul(new.len() + 1) > DIFFERENCE_CELLS {
        let count = |lines: &[&str]| u32::try_from(lines.len()).unwrap_or(u32::MAX);
        return LineDifference::TooLong {
            before: count(&all_old),
            now: count(&all_new),
        };
    }
    let line = |change: LineChange, text: &str| Line {
        change,
        text: text.to_owned(),
    };
    // The longest common subsequence of the lines between, by the table of
    // its lengths over the suffixes.
    let mut common = vec![vec![0usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i][j] = if old[i] == new[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut lines: Vec<Line> = all_old[..head]
        .iter()
        .map(|text| line(LineChange::Kept, text))
        .collect();
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            lines.push(line(LineChange::Kept, old[i]));
            i += 1;
            j += 1;
        } else if j == new.len() || (i < old.len() && common[i + 1][j] >= common[i][j + 1]) {
            lines.push(line(LineChange::Removed, old[i]));
            i += 1;
        } else {
            lines.push(line(LineChange::Added, new[j]));
            j += 1;
        }
    }
    lines.extend(
        all_old[all_old.len() - tail..]
            .iter()
            .map(|text| line(LineChange::Kept, text)),
    );
    LineDifference::Lines { lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines as the terminal prints them.
    fn printed(difference: &LineDifference) -> Vec<String> {
        match difference {
            LineDifference::Lines { lines } => lines
                .iter()
                .map(|line| {
                    let mark = match line.change {
                        LineChange::Kept => ' ',
                        LineChange::Removed => '-',
                        LineChange::Added => '+',
                    };
                    format!("{mark} {}", line.text)
                })
                .collect(),
            LineDifference::TooLong { before, now } => vec![format!("too long: {before} {now}")],
        }
    }

    #[test]
    fn a_long_text_is_compared_line_by_line_within_a_bound() {
        let numbered = |count: usize, changed: Option<usize>| -> String {
            (0..count)
                .map(|line| {
                    if Some(line) == changed {
                        format!("line {line}, edited\n")
                    } else {
                        format!("line {line}\n")
                    }
                })
                .collect()
        };

        // An ordinary text.
        assert_eq!(
            printed(&line_by_line("one\ntwo\nthree\n", "one\n2\nthree\nfour\n")),
            ["  one", "- two", "+ 2", "  three", "+ four"]
        );

        // A long text with a short edit is compared: what the two share at
        // the start and at the end takes no table.
        let lines = printed(&line_by_line(
            &numbered(20_000, None),
            &numbered(20_000, Some(9_000)),
        ));
        assert_eq!(lines.len(), 20_001);
        assert_eq!(lines[8_999], "  line 8999");
        assert_eq!(lines[9_000], "- line 9000");
        assert_eq!(lines[9_001], "+ line 9000, edited");
        assert_eq!(lines[20_000], "  line 19999");

        // Two long texts that share nothing are not.
        let other = (0..3_000)
            .map(|line| format!("other {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            line_by_line(&numbered(2_000, None), &other),
            LineDifference::TooLong {
                before: 2_000,
                now: 3_000
            }
        );
    }
}

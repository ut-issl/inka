//! Words of a command printed for the reviewer to run.

/// `text` as one word the shell takes as it is — a POSIX shell, or on
/// Windows the rules programs split their command line by: as it is written
/// when nothing in it means anything to the shell, and quoted otherwise. A
/// quote inside it is kept: a POSIX shell is given `'\''` for it.
///
/// A backslash is left as it is on Windows alone, where it separates the
/// names of a path; a POSIX shell takes it away.
#[must_use]
pub fn word(text: &str, windows: bool) -> String {
    let plain = !text.is_empty()
        && text.chars().all(|char| {
            char.is_ascii_alphanumeric() || "-_./:+".contains(char) || (windows && char == '\\')
        });
    if plain {
        text.to_owned()
    } else if windows {
        // Backslashes before the closing quote are doubled, or the last
        // would escape it.
        let trailing = text.len() - text.trim_end_matches('\\').len();
        format!("\"{text}{}\"", "\\".repeat(trailing))
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::word;

    #[test]
    fn a_word_is_written_as_it_is_when_the_shell_leaves_it_as_it_is() {
        for windows in [false, true] {
            assert_eq!(word(".", windows), ".");
            assert_eq!(word("../my-argument", windows), "../my-argument");
        }
    }

    #[test]
    fn a_word_with_a_space_or_a_quote_is_quoted_with_the_quote_kept() {
        assert_eq!(word("my argument", false), "'my argument'");
        assert_eq!(word("it's", false), r"'it'\''s'");
        assert_eq!(
            word("/tmp/O'Brien project", false),
            r"'/tmp/O'\''Brien project'"
        );
        assert_eq!(word("my argument", true), "\"my argument\"");
        assert_eq!(word(r"C:\my argument\", true), r#""C:\my argument\\""#);
    }

    #[test]
    fn a_backslash_is_quoted_where_a_posix_shell_would_take_it_away() {
        assert_eq!(word(r"my\dir", false), r"'my\dir'");
        assert_eq!(word(r"C:\work\my-argument", true), r"C:\work\my-argument");
    }
}

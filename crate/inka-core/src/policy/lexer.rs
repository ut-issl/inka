//! Tokens of a policy file.
//!
//! The lexical rules are those of the argument (`spec.md` → DSL syntax): `//`
//! line comments, identifiers matching `[A-Za-z_][A-Za-z0-9_-]*`, `::`
//! between the segments of a namespaced id, tags written as in the argument,
//! and double-quoted single-line strings without escapes. A policy also needs
//! numbers, parentheses, `*` and the comparison operators of `when`, which the
//! argument has no use for, so it has a lexer of its own rather than a mode of
//! [`crate::lexer`]. Words such as `role` or `accept` are identifiers here: the
//! parser reads them by position, so a role may be named `list` without a
//! clash.

use unicode_normalization::UnicodeNormalization;

use crate::lexer::is_tag_name;
use crate::source::{Error, FileId, Span, Spanned};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Ident(String),
    Tag(String),
    String(String),
    Number(String),
    LeftBrace,
    RightBrace,
    LeftParen,
    RightParen,
    Colon,
    DoubleColon,
    Comma,
    Star,
    Less,
    LessEqual,
    EqualEqual,
    GreaterEqual,
    Greater,
    /// A `//` comment, running to the end of its line.
    Comment {
        /// The text after `//`, without one following space and without
        /// trailing whitespace, NFC-normalized.
        text: String,
        /// Whether another token precedes the comment on its line.
        trailing: bool,
        /// Whether the line right after the comment is blank.
        blank_line_after: bool,
    },
}

impl TokenKind {
    /// How the token is named in a message about what was found.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Tag(name) => format!("`#{name}`"),
            Self::String(text) => format!("\"{text}\""),
            Self::Ident(text) | Self::Number(text) => format!("`{text}`"),
            Self::LeftBrace => "`{`".to_owned(),
            Self::RightBrace => "`}`".to_owned(),
            Self::LeftParen => "`(`".to_owned(),
            Self::RightParen => "`)`".to_owned(),
            Self::Colon => "`:`".to_owned(),
            Self::DoubleColon => "`::`".to_owned(),
            Self::Comma => "`,`".to_owned(),
            Self::Star => "`*`".to_owned(),
            Self::Less => "`<`".to_owned(),
            Self::LessEqual => "`<=`".to_owned(),
            Self::EqualEqual => "`==`".to_owned(),
            Self::GreaterEqual => "`>=`".to_owned(),
            Self::Greater => "`>`".to_owned(),
            Self::Comment { .. } => "a comment".to_owned(),
        }
    }
}

pub(crate) type Token = Spanned<TokenKind>;

/// Splits a policy file into tokens, comments included, in source order, and
/// the errors met on the way.
///
/// An error is a character that cannot start a token, an unterminated string,
/// a `#` without a tag name, or a lone `=`. The lexer reports it, skips what
/// it covers, and goes on, so the parser still reads every declaration the
/// error is not in.
pub(crate) fn lex(file_id: FileId, input: &str) -> (Vec<Token>, Vec<Error>) {
    let mut lexer = Lexer {
        file_id,
        input,
        offset: 0,
        line_has_token: false,
    };
    let mut tokens = Vec::new();
    let mut errors = Vec::new();
    loop {
        let start = lexer.offset;
        match lexer.next() {
            Ok(Some(token)) => tokens.push(token),
            Ok(None) => break,
            Err(error) => {
                // Every error covers at least the character it starts at,
                // so the lexer always moves on.
                let end = error.span.map_or(start + 1, |span| span.end.max(start + 1));
                lexer.offset = end.min(input.len());
                errors.push(error);
            }
        }
    }
    (tokens, errors)
}

struct Lexer<'a> {
    file_id: FileId,
    input: &'a str,
    offset: usize,
    line_has_token: bool,
}

impl Lexer<'_> {
    fn next(&mut self) -> Result<Option<Token>, Error> {
        self.skip_whitespace();
        let Some(byte) = self.byte(0) else {
            return Ok(None);
        };
        let start = self.offset;
        let kind = match byte {
            b'/' if self.byte(1) == Some(b'/') => return Ok(Some(self.comment())),
            b'{' => self.punct(1, TokenKind::LeftBrace),
            b'}' => self.punct(1, TokenKind::RightBrace),
            b'(' => self.punct(1, TokenKind::LeftParen),
            b')' => self.punct(1, TokenKind::RightParen),
            b',' => self.punct(1, TokenKind::Comma),
            b'*' => self.punct(1, TokenKind::Star),
            b':' if self.byte(1) == Some(b':') => self.punct(2, TokenKind::DoubleColon),
            b':' => self.punct(1, TokenKind::Colon),
            b'<' if self.byte(1) == Some(b'=') => self.punct(2, TokenKind::LessEqual),
            b'<' => self.punct(1, TokenKind::Less),
            b'>' if self.byte(1) == Some(b'=') => self.punct(2, TokenKind::GreaterEqual),
            b'>' => self.punct(1, TokenKind::Greater),
            b'=' if self.byte(1) == Some(b'=') => self.punct(2, TokenKind::EqualEqual),
            b'=' => {
                return Err(self.error(start, start + 1, "expected `==`, found a lone `=`"));
            }
            b'"' => self.string()?,
            b'#' => self.tag()?,
            b'0'..=b'9' => {
                self.take_while(|byte| byte.is_ascii_digit());
                TokenKind::Number(self.input[start..self.offset].to_owned())
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                self.take_while(is_ident_continue);
                TokenKind::Ident(self.input[start..self.offset].to_owned())
            }
            _ => {
                let character = self.input[start..].chars().next().unwrap_or_default();
                let end = start + character.len_utf8();
                return Err(self.error(start, end, format!("unexpected character `{character}`")));
            }
        };
        self.line_has_token = true;
        Ok(Some(Spanned {
            span: self.span(start, self.offset),
            value: kind,
        }))
    }

    fn skip_whitespace(&mut self) {
        while let Some(byte) = self.byte(0) {
            if byte == b'\n' {
                self.line_has_token = false;
            } else if !byte.is_ascii_whitespace() {
                break;
            }
            self.offset += 1;
        }
    }

    fn punct(&mut self, length: usize, kind: TokenKind) -> TokenKind {
        self.offset += length;
        kind
    }

    fn comment(&mut self) -> Token {
        let start = self.offset;
        let line_end = self.line_end(start);
        let body = &self.input[start + "//".len()..line_end];
        let body = body.strip_prefix(' ').unwrap_or(body);
        let text: String = body.trim_end().nfc().collect();
        let next_line_start = (line_end + 1).min(self.input.len());
        let next_line = &self.input[next_line_start..self.line_end(next_line_start)];
        let blank_line_after = next_line_start < self.input.len() && next_line.trim().is_empty();
        self.offset = line_end;
        Spanned {
            span: self.span(start, line_end),
            value: TokenKind::Comment {
                text,
                trailing: self.line_has_token,
                blank_line_after,
            },
        }
    }

    fn string(&mut self) -> Result<TokenKind, Error> {
        let start = self.offset;
        self.offset += 1;
        loop {
            match self.byte(0) {
                Some(b'"') => {
                    self.offset += 1;
                    let text = &self.input[start + 1..self.offset - 1];
                    return Ok(TokenKind::String(text.nfc().collect()));
                }
                None | Some(b'\n' | b'\r') => {
                    return Err(self.error(start, self.offset, "unterminated string"));
                }
                Some(_) => self.offset += 1,
            }
        }
    }

    fn tag(&mut self) -> Result<TokenKind, Error> {
        let start = self.offset;
        self.offset += 1;
        self.take_while(is_ident_continue);
        let name = &self.input[start + 1..self.offset];
        if !is_tag_name(name) {
            return Err(self.error(start, self.offset, "expected a tag name after `#`"));
        }
        Ok(TokenKind::Tag(name.to_owned()))
    }

    fn take_while(&mut self, keep: impl Fn(u8) -> bool) {
        while self.byte(0).is_some_and(&keep) {
            self.offset += 1;
        }
    }

    fn line_end(&self, from: usize) -> usize {
        self.input[from..]
            .find('\n')
            .map_or(self.input.len(), |index| from + index)
    }

    fn byte(&self, ahead: usize) -> Option<u8> {
        self.input.as_bytes().get(self.offset + ahead).copied()
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span {
            file_id: self.file_id,
            start,
            end,
        }
    }

    fn error(&self, start: usize, end: usize, message: impl Into<String>) -> Error {
        Error::new(self.span(start, end), message)
    }
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceMap;

    fn kinds(input: &str) -> Vec<TokenKind> {
        let mut map = SourceMap::new();
        let file_id = map.add_file("test.inkapolicy".into(), input.to_owned());
        let (tokens, errors) = lex(file_id, input);
        assert!(errors.is_empty(), "input should lex: {errors:?}");
        tokens.into_iter().map(|token| token.value).collect()
    }

    fn lex_error(input: &str) -> Error {
        let mut map = SourceMap::new();
        let file_id = map.add_file("test.inkapolicy".into(), input.to_owned());
        let (_, errors) = lex(file_id, input);
        errors.into_iter().next().expect("input should not lex")
    }

    fn span_of(error: &Error) -> (usize, usize) {
        error
            .span
            .map(|span| (span.start, span.end))
            .expect("a positioned error")
    }

    #[test]
    fn normalizes_strings_and_comments_to_nfc_and_keeps_the_byte_spans() {
        // Arrange: `e` followed by a combining acute accent, three bytes.
        let input = "role r { \"Re\u{301}ne\" } // e\u{301}cole";
        let mut map = SourceMap::new();
        let file_id = map.add_file("test.inkapolicy".into(), input.to_owned());

        // Act
        let (tokens, errors) = lex(file_id, input);

        // Assert
        assert!(errors.is_empty(), "{errors:?}");
        let string = &tokens[3];
        assert_eq!(string.value, TokenKind::String("R\u{e9}ne".into()));
        assert_eq!((string.span.start, string.span.end), (9, 17));
        assert!(matches!(
            &tokens[5].value,
            TokenKind::Comment { text, .. } if text == "\u{e9}cole"
        ));
    }

    #[test]
    fn an_unexpected_multibyte_character_is_reported_over_all_its_bytes() {
        // Act
        let actual = lex_error("role r { \u{3042} }");

        // Assert
        assert_eq!(actual.message, "unexpected character `\u{3042}`");
        assert_eq!(span_of(&actual), (9, 12));
    }

    #[test]
    fn a_lone_hash_is_reported_at_its_position() {
        // Act
        let actual = lex_error("accept * # { }");

        // Assert
        assert_eq!(actual.message, "expected a tag name after `#`");
        assert_eq!(span_of(&actual), (9, 10));
    }

    #[test]
    fn goes_on_after_an_error() {
        // Arrange
        let input = "a = b ; c";
        let mut map = SourceMap::new();
        let file_id = map.add_file("test.inkapolicy".into(), input.to_owned());

        // Act
        let (tokens, errors) = lex(file_id, input);

        // Assert
        let words: Vec<&TokenKind> = tokens.iter().map(|token| &token.value).collect();
        assert_eq!(
            words,
            [
                &TokenKind::Ident("a".into()),
                &TokenKind::Ident("b".into()),
                &TokenKind::Ident("c".into())
            ]
        );
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn reads_the_punctuation_of_a_rule() {
        // Arrange
        let input = "accept * #power when phase >= cdr { require: any(2) and role(x, 1) }";

        // Act
        let actual = kinds(input);

        // Assert
        assert_eq!(
            actual,
            vec![
                TokenKind::Ident("accept".into()),
                TokenKind::Star,
                TokenKind::Tag("power".into()),
                TokenKind::Ident("when".into()),
                TokenKind::Ident("phase".into()),
                TokenKind::GreaterEqual,
                TokenKind::Ident("cdr".into()),
                TokenKind::LeftBrace,
                TokenKind::Ident("require".into()),
                TokenKind::Colon,
                TokenKind::Ident("any".into()),
                TokenKind::LeftParen,
                TokenKind::Number("2".into()),
                TokenKind::RightParen,
                TokenKind::Ident("and".into()),
                TokenKind::Ident("role".into()),
                TokenKind::LeftParen,
                TokenKind::Ident("x".into()),
                TokenKind::Comma,
                TokenKind::Number("1".into()),
                TokenKind::RightParen,
                TokenKind::RightBrace,
            ]
        );
    }

    #[test]
    fn tells_the_comparison_operators_apart() {
        // Arrange & Act
        let actual = kinds("< <= == >= > : ::");

        // Assert
        assert_eq!(
            actual,
            vec![
                TokenKind::Less,
                TokenKind::LessEqual,
                TokenKind::EqualEqual,
                TokenKind::GreaterEqual,
                TokenKind::Greater,
                TokenKind::Colon,
                TokenKind::DoubleColon,
            ]
        );
    }

    #[test]
    fn reads_strings_accounts_and_hyphenated_words() {
        // Arrange & Act
        let actual = kinds("{ \"carol@example.com\", id(github:583231) } review-args");

        // Assert
        assert_eq!(
            actual,
            vec![
                TokenKind::LeftBrace,
                TokenKind::String("carol@example.com".into()),
                TokenKind::Comma,
                TokenKind::Ident("id".into()),
                TokenKind::LeftParen,
                TokenKind::Ident("github".into()),
                TokenKind::Colon,
                TokenKind::Number("583231".into()),
                TokenKind::RightParen,
                TokenKind::RightBrace,
                TokenKind::Ident("review-args".into()),
            ]
        );
    }

    #[test]
    fn marks_trailing_comments_and_the_blank_line_after() {
        // Arrange & Act
        let actual = kinds("//  head  \n\nrole a { b } // tail\n// own\nx");

        // Assert
        assert_eq!(
            actual[0],
            TokenKind::Comment {
                text: " head".into(),
                trailing: false,
                blank_line_after: true,
            }
        );
        assert_eq!(
            actual[6],
            TokenKind::Comment {
                text: "tail".into(),
                trailing: true,
                blank_line_after: false,
            }
        );
        assert_eq!(
            actual[7],
            TokenKind::Comment {
                text: "own".into(),
                trailing: false,
                blank_line_after: false,
            }
        );
    }

    #[test]
    fn reports_a_lone_equals_sign_at_its_position() {
        // Arrange & Act
        let actual = lex_error("when phase = cdr");

        // Assert
        assert_eq!(actual.message, "expected `==`, found a lone `=`");
        assert_eq!(
            actual.span.map(|span| (span.start, span.end)),
            Some((11, 12))
        );
    }

    #[test]
    fn reports_an_unterminated_string() {
        // Arrange & Act
        let actual = lex_error("role a { \"carol\n }");

        // Assert
        assert_eq!(actual.message, "unterminated string");
    }

    #[test]
    fn reports_a_character_that_starts_no_token() {
        // Arrange & Act
        let actual = lex_error("role a { b; }");

        // Assert
        assert_eq!(actual.message, "unexpected character `;`");
    }
}

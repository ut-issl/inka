//! Recursive-descent parser for policy files.
//!
//! The grammar is the one of `docs/en/design/policy-language.md` → Grammar.
//! The parser only fits text into [`super::ast`]; whether a role exists or a
//! predicate is allowed under a label is checked later, on the tree.
//!
//! Recovery is per declaration: an error is recorded, and the parser skips to
//! the end of the declaration it is in (its closing `}`, or the next word that
//! starts a declaration), so one broken rule does not hide the rest.
//!
//! Comments follow the attachment rules of the argument (`spec.md` →
//! Comments): the anchors are a declaration, a property (`require:`,
//! `only:`) and an entry of a list (a member, a phase, an `except` pattern,
//! a filter). A trailing comment goes to the innermost anchor of the token
//! before it; an own-line comment to the anchor its next token begins, or to
//! the innermost anchor around it. The run of comment lines at the top of the
//! file, when a blank line follows, is the file's own comment, and so is a
//! comment after the last declaration.

use super::ast::{
    Atom, Compare, Current, Declaration, DeclarationKind, Entry, Expr, Filter, Label, Member, Mode,
    Owner, Part, Pattern, Phases, Policy, Property, Role, Rule, Selector, Target, When,
};
use super::lexer::{Token, TokenKind, lex};
use crate::source::{Error, FileId, Span, Spanned};

/// The outcome of parsing a policy file: every declaration that could be read,
/// and every error, in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parse {
    pub policy: Policy,
    pub errors: Vec<Error>,
}

/// Reads the text of a policy file.
#[must_use]
pub fn parse(file_id: FileId, text: &str) -> Parse {
    let (tokens, lex_errors) = lex(file_id, text);
    let mut parse = Parser::new(file_id, tokens, text.len()).parse_file();
    if !lex_errors.is_empty() {
        parse.errors.extend(lex_errors);
        parse
            .errors
            .sort_by_key(|error| error.span.map(|span| span.start));
    }
    parse
}

/// What a comment can attach to inside one declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Anchor {
    Declaration,
    Member(usize),
    Phase(usize),
    Except(usize),
    Require,
    Only,
    Filter(usize),
}

/// The tokens one anchor covers, as inclusive indices into the token stream
/// without comments.
#[derive(Debug, Clone, Copy)]
struct AnchorRange {
    anchor: Anchor,
    first: usize,
    last: usize,
}

impl AnchorRange {
    fn covers(&self, index: usize) -> bool {
        self.first <= index && index <= self.last
    }
}

struct Comment {
    text: String,
    /// Index of the first token after the comment.
    next: usize,
    trailing: bool,
    blank_line_after: bool,
}

/// An error that ends the current declaration.
struct Bail;

type Step<T> = Result<T, Bail>;

struct Parser {
    file_id: FileId,
    tokens: Vec<Token>,
    comments: std::collections::VecDeque<Comment>,
    position: usize,
    errors: Vec<Error>,
    /// Anchors of the declaration being read.
    anchors: Vec<AnchorRange>,
    /// The length of the text, where a finding at the end of the file points.
    end: usize,
}

const DECLARATION_WORDS: [&str; 7] = [
    "role", "phases", "current", "accept", "resolved", "release", "hold",
];

impl Parser {
    fn new(file_id: FileId, all: Vec<Token>, end: usize) -> Self {
        let mut tokens = Vec::new();
        let mut comments = std::collections::VecDeque::new();
        for token in all {
            match token.value {
                TokenKind::Comment {
                    text,
                    trailing,
                    blank_line_after,
                } => comments.push_back(Comment {
                    text,
                    next: tokens.len(),
                    trailing,
                    blank_line_after,
                }),
                _ => tokens.push(token),
            }
        }
        Self {
            file_id,
            tokens,
            comments,
            position: 0,
            errors: Vec::new(),
            anchors: Vec::new(),
            end,
        }
    }

    fn parse_file(mut self) -> Parse {
        let mut file_lines = self.take_file_header();
        let mut declarations = Vec::new();
        while self.position < self.tokens.len() {
            let first = self.position;
            self.anchors.clear();
            if let Ok(kind) = self.declaration() {
                let last = self.position - 1;
                self.anchors.push(AnchorRange {
                    anchor: Anchor::Declaration,
                    first,
                    last,
                });
                let mut declaration = Declaration {
                    span: self.join(self.tokens[first].span, self.tokens[last].span),
                    comment: None,
                    kind,
                };
                self.attach_comments(last, &mut declaration);
                declarations.push(declaration);
            } else {
                self.recover(first);
                // The comments of a declaration that could not be read have
                // no element left to carry them, so they go to the file, as
                // in the argument.
                let last = self.position.saturating_sub(1);
                let comments = self.take_comments_through(last);
                file_lines.extend(comments.into_iter().map(|comment| comment.text));
            }
        }
        file_lines.extend(self.comments.drain(..).map(|comment| comment.text));
        Parse {
            policy: Policy {
                comment: join_lines(&file_lines),
                declarations,
            },
            errors: self.errors,
        }
    }

    // ------------------------------------------------------------ declarations

    fn declaration(&mut self) -> Step<DeclarationKind> {
        let word = self.expect_ident("a declaration (`role`, `phases`, `current` or a rule)")?;
        match word.value.as_str() {
            "role" => self.role().map(DeclarationKind::Role),
            "phases" => self.phases().map(DeclarationKind::Phases),
            "current" => Ok(DeclarationKind::Current(Current {
                phase: self.expect_ident("a phase after `current`")?,
            })),
            "accept" => self.rule(word.span, Label::Accept).map(|rule| DeclarationKind::Rule(Box::new(rule))),
            "resolved" => self.rule(word.span, Label::Resolved).map(|rule| DeclarationKind::Rule(Box::new(rule))),
            "release" => self.rule(word.span, Label::Release).map(|rule| DeclarationKind::Rule(Box::new(rule))),
            "hold" => self.rule(word.span, Label::Hold).map(|rule| DeclarationKind::Rule(Box::new(rule))),
            other => self.fail(
                word.span,
                format!(
                    "expected a declaration (`role`, `phases`, `current`, `accept`, `resolved`, `release` or `hold`), found `{other}`"
                ),
            ),
        }
    }

    fn role(&mut self) -> Step<Role> {
        let name = self.expect_ident("a role name after `role`")?;
        let mut tags = Vec::new();
        if self.eat_word("for") {
            tags = self.tags();
            if tags.is_empty() {
                let span = self.current_span();
                return self.fail(span, "expected a tag after `for`");
            }
        }
        self.expect(&TokenKind::LeftBrace, "`{` to open the members of the role")?;
        let members = self.list(Anchor::Member, Self::member)?;
        Ok(Role {
            name,
            tags,
            members,
        })
    }

    fn phases(&mut self) -> Step<Phases> {
        self.expect(&TokenKind::LeftBrace, "`{` after `phases`")?;
        let phases = self.list(Anchor::Phase, |parser| {
            parser
                .expect_ident("a phase")
                .map(|phase| (phase.span, phase.value))
        })?;
        if phases.is_empty() {
            let span = self.tokens[self.position - 1].span;
            return self.fail(span, "`phases` lists no phase");
        }
        Ok(Phases { phases })
    }

    /// Reads `entry, entry, ... }` after an opening `{`, consuming the `}`. A
    /// trailing comma is allowed.
    fn list<T>(
        &mut self,
        anchor: fn(usize) -> Anchor,
        mut entry: impl FnMut(&mut Self) -> Step<(Span, T)>,
    ) -> Step<Vec<Entry<T>>> {
        let mut entries = Vec::new();
        loop {
            if self.eat(&TokenKind::RightBrace) {
                return Ok(entries);
            }
            let first = self.position;
            let (span, value) = entry(self)?;
            let has_comma = self.eat(&TokenKind::Comma);
            self.anchors.push(AnchorRange {
                anchor: anchor(entries.len()),
                first,
                last: self.position - 1,
            });
            entries.push(Entry {
                span,
                value,
                comment: None,
            });
            if !has_comma {
                self.expect(&TokenKind::RightBrace, "`,` or `}`")?;
                return Ok(entries);
            }
        }
    }

    fn member(&mut self) -> Step<(Span, Member)> {
        let token = self.peek_or_fail("a member: a name, a string or `id(...)`")?;
        match token.value.clone() {
            TokenKind::String(text) => {
                self.position += 1;
                Ok((token.span, Member::Name(text)))
            }
            TokenKind::Ident(word)
                if word == "id" && self.peek_at(1) == Some(&TokenKind::LeftParen) =>
            {
                self.position += 2;
                let provider = self.expect_ident("a provider such as `github` in `id(...)`")?;
                self.expect(&TokenKind::Colon, "`:` between the provider and the number")?;
                let number = self.expect_number("an account number")?;
                let close = self.expect(&TokenKind::RightParen, "`)` to close `id(...)`")?;
                Ok((
                    self.join(token.span, close),
                    Member::Account {
                        provider: provider.value,
                        number: number.value,
                    },
                ))
            }
            TokenKind::Ident(word) => {
                self.position += 1;
                Ok((token.span, Member::Name(word)))
            }
            other => self.fail(
                token.span,
                format!(
                    "expected a member: a name, a string or `id(...)`, found {}",
                    other.describe()
                ),
            ),
        }
    }

    // ------------------------------------------------------------ rules

    fn rule(&mut self, label_span: Span, label: Label) -> Step<Rule> {
        let label = Spanned {
            span: label_span,
            value: label,
        };
        let target = self.target(label.value)?;
        let mut held = Vec::new();
        if self.eat_word("held") {
            held = self.tags();
            if held.is_empty() {
                let span = self.current_span();
                return self.fail(span, "expected a tag after `held`");
            }
        }
        let when = if self.at_word("when") {
            Some(self.when()?)
        } else {
            None
        };
        self.expect(&TokenKind::LeftBrace, "`{` to open the body of the rule")?;
        let (require, only) = self.body()?;
        Ok(Rule {
            label,
            target,
            held,
            when,
            require,
            only,
        })
    }

    fn target(&mut self, label: Label) -> Step<Spanned<Target>> {
        let start = self.current_span();
        if self.at_word("policy") {
            let word = self.tokens[self.position].span;
            self.position += 1;
            if label != Label::Accept {
                return self.fail(word, "only an `accept` rule can apply to the policy");
            }
            let part = self.part()?;
            return Ok(Spanned {
                span: self.join(start, self.previous_span()),
                value: Target::Policy(part),
            });
        }
        let selector = self.selector()?;
        Ok(Spanned {
            span: self.join(start, self.previous_span()),
            value: Target::Nodes(selector),
        })
    }

    fn part(&mut self) -> Step<Option<Part>> {
        let Some(TokenKind::Ident(word)) = self.peek() else {
            return Ok(None);
        };
        let part = match word.as_str() {
            "role" => {
                self.position += 1;
                if self.eat(&TokenKind::Star) {
                    Part::Role(None)
                } else {
                    Part::Role(Some(
                        self.expect_ident("a role name or `*` after `role`")?.value,
                    ))
                }
            }
            "phases" => {
                self.position += 1;
                Part::Phases
            }
            "current" => {
                self.position += 1;
                Part::Current
            }
            "list" => {
                self.position += 1;
                Part::List
            }
            "rule" => {
                self.position += 1;
                let pattern = if self.at_pattern() {
                    Some(self.pattern()?.value)
                } else {
                    None
                };
                let tags = self.tags().into_iter().map(|tag| tag.value).collect();
                Part::Rule { pattern, tags }
            }
            _ => return Ok(None),
        };
        Ok(Some(part))
    }

    fn selector(&mut self) -> Step<Selector> {
        let mut mode = None;
        if let Some(TokenKind::Ident(word)) = self.peek()
            && let Some(value) = mode_of(word)
            && self.at_pattern_after(1)
        {
            mode = Some(Spanned {
                span: self.tokens[self.position].span,
                value,
            });
            self.position += 1;
        }
        // The target is required, so any word is an id here, even one that
        // could start a clause after it.
        if !matches!(self.peek(), Some(TokenKind::Star | TokenKind::Ident(_))) {
            let span = self.current_span();
            return self.fail(span, "expected `*` or a node id");
        }
        let pattern = self.pattern()?;
        let tags = self.tags();
        let mut except = Vec::new();
        if self.eat_word("except") {
            loop {
                let first = self.position;
                if !matches!(self.peek(), Some(TokenKind::Star | TokenKind::Ident(_))) {
                    let span = self.current_span();
                    return self.fail(span, "expected `*` or a node id after `except`");
                }
                let pattern = self.pattern()?;
                let has_comma = self.eat(&TokenKind::Comma);
                self.anchors.push(AnchorRange {
                    anchor: Anchor::Except(except.len()),
                    first,
                    last: self.position - 1,
                });
                except.push(Entry {
                    span: pattern.span,
                    value: pattern.value,
                    comment: None,
                });
                if !has_comma {
                    break;
                }
            }
        }
        Ok(Selector {
            mode,
            pattern,
            tags,
            except,
        })
    }

    fn at_pattern(&self) -> bool {
        self.at_pattern_after(0)
    }

    fn at_pattern_after(&self, ahead: usize) -> bool {
        match self.peek_at(ahead) {
            Some(TokenKind::Star) => true,
            // A word that opens a clause is one segment of an id where `::`
            // follows it: `when::*` is the namespace `when`.
            Some(TokenKind::Ident(word)) => {
                !matches!(word.as_str(), "except" | "held" | "when")
                    || self.peek_at(ahead + 1) == Some(&TokenKind::DoubleColon)
            }
            _ => false,
        }
    }

    fn pattern(&mut self) -> Step<Spanned<Pattern>> {
        let start = self.current_span();
        if self.eat(&TokenKind::Star) {
            return Ok(Spanned {
                span: start,
                value: Pattern::All,
            });
        }
        let mut id = self.expect_ident("`*` or a node id")?.value;
        while self.eat(&TokenKind::DoubleColon) {
            if self.eat(&TokenKind::Star) {
                return Ok(Spanned {
                    span: self.join(start, self.previous_span()),
                    value: Pattern::Namespace(id),
                });
            }
            id.push_str("::");
            id.push_str(&self.expect_ident("an id or `*` after `::`")?.value);
        }
        Ok(Spanned {
            span: self.join(start, self.previous_span()),
            value: Pattern::Id(id),
        })
    }

    fn when(&mut self) -> Step<Spanned<When>> {
        let start = self.current_span();
        self.position += 1;
        if !self.eat_word("phase") {
            let span = self.current_span();
            return self.fail(span, "expected `phase` after `when`");
        }
        let token = self.peek_or_fail("a comparison (`<`, `<=`, `==`, `>=` or `>`)")?;
        let compare = match token.value {
            TokenKind::Less => Compare::Less,
            TokenKind::LessEqual => Compare::LessEqual,
            TokenKind::EqualEqual => Compare::Equal,
            TokenKind::GreaterEqual => Compare::GreaterEqual,
            TokenKind::Greater => Compare::Greater,
            ref other => {
                return self.fail(
                    token.span,
                    format!(
                        "expected a comparison (`<`, `<=`, `==`, `>=` or `>`), found {}",
                        other.describe()
                    ),
                );
            }
        };
        self.position += 1;
        let phase = self.expect_ident("a phase")?;
        Ok(Spanned {
            span: self.join(start, phase.span),
            value: When { compare, phase },
        })
    }

    #[allow(clippy::type_complexity)]
    fn body(&mut self) -> Step<(Option<Property<Expr>>, Option<Property<Vec<Entry<Filter>>>>)> {
        let mut require = None;
        let mut only = None;
        loop {
            if self.eat(&TokenKind::RightBrace) {
                return Ok((require, only));
            }
            let first = self.position;
            let word = self.expect_ident("`require:`, `only:` or `}`")?;
            match word.value.as_str() {
                "require" => {
                    if require.is_some() {
                        return self.fail(word.span, "`require:` is written twice");
                    }
                    self.expect(&TokenKind::Colon, "`:` after `require`")?;
                    let value = self.expr()?;
                    self.anchors.push(AnchorRange {
                        anchor: Anchor::Require,
                        first,
                        last: self.position - 1,
                    });
                    require = Some(Property {
                        span: self.join(word.span, self.previous_span()),
                        value,
                        comment: None,
                    });
                }
                "only" => {
                    if only.is_some() {
                        return self.fail(word.span, "`only:` is written twice");
                    }
                    self.expect(&TokenKind::Colon, "`:` after `only`")?;
                    let value = self.filters()?;
                    self.anchors.push(AnchorRange {
                        anchor: Anchor::Only,
                        first,
                        last: self.position - 1,
                    });
                    only = Some(Property {
                        span: self.join(word.span, self.previous_span()),
                        value,
                        comment: None,
                    });
                }
                other => {
                    return self.fail(
                        word.span,
                        format!("expected `require:`, `only:` or `}}`, found `{other}`"),
                    );
                }
            }
        }
    }

    fn filters(&mut self) -> Step<Vec<Entry<Filter>>> {
        let mut filters = Vec::new();
        loop {
            let first = self.position;
            let (span, filter) = self.filter()?;
            let has_comma = self.eat(&TokenKind::Comma);
            self.anchors.push(AnchorRange {
                anchor: Anchor::Filter(filters.len()),
                first,
                last: self.position - 1,
            });
            filters.push(Entry {
                span,
                value: filter,
                comment: None,
            });
            if !has_comma {
                return Ok(filters);
            }
        }
    }

    fn filter(&mut self) -> Step<(Span, Filter)> {
        let word = self.expect_ident("a filter (`fresh`, `signed` or `frontend(...)`)")?;
        match word.value.as_str() {
            "signed" => Ok((word.span, Filter::Signed)),
            "fresh" => {
                if self.eat(&TokenKind::LeftParen) {
                    let phase = self.expect_ident("a phase in `fresh(...)`")?;
                    let close = self.expect(&TokenKind::RightParen, "`)` to close `fresh(...)`")?;
                    Ok((
                        self.join(word.span, close),
                        Filter::Fresh(Some(phase.value)),
                    ))
                } else {
                    Ok((word.span, Filter::Fresh(None)))
                }
            }
            "frontend" => {
                self.expect(&TokenKind::LeftParen, "`(` after `frontend`")?;
                let mut names = vec![self.expect_ident("a front end")?.value];
                while self.eat(&TokenKind::Comma) {
                    names.push(self.expect_ident("a front end")?.value);
                }
                let close = self.expect(&TokenKind::RightParen, "`)` to close `frontend(...)`")?;
                Ok((self.join(word.span, close), Filter::Frontend(names)))
            }
            other => self.fail(
                word.span,
                format!(
                    "expected a filter (`fresh`, `signed` or `frontend(...)`), found `{other}`"
                ),
            ),
        }
    }

    // ------------------------------------------------------------ expressions

    fn expr(&mut self) -> Step<Expr> {
        let mut operands = vec![self.term()?];
        while self.eat_word("or") {
            operands.push(self.term()?);
        }
        Ok(collapse(operands, Expr::Or))
    }

    fn term(&mut self) -> Step<Expr> {
        let mut operands = vec![self.atom()?];
        while self.eat_word("and") {
            operands.push(self.atom()?);
        }
        Ok(collapse(operands, Expr::And))
    }

    fn atom(&mut self) -> Step<Expr> {
        if self.eat(&TokenKind::LeftParen) {
            let inner = self.expr()?;
            self.expect(&TokenKind::RightParen, "`)` to close the group")?;
            return Ok(inner);
        }
        let word = self.expect_ident("a predicate")?;
        let atom = match word.value.as_str() {
            "holder" => Atom::Holder,
            "forbidden" => Atom::Forbidden,
            "eval-clean" => Atom::EvalClean,
            "any" => {
                self.expect(&TokenKind::LeftParen, "`(` after `any`")?;
                let count = self.count()?;
                self.expect(&TokenKind::RightParen, "`)` to close `any(...)`")?;
                Atom::Any(count)
            }
            "role" => {
                self.expect(&TokenKind::LeftParen, "`(` after `role`")?;
                let name = self.expect_ident("a role name")?.value;
                let count = if self.eat(&TokenKind::Comma) {
                    Some(self.count()?)
                } else {
                    None
                };
                self.expect(&TokenKind::RightParen, "`)` to close `role(...)`")?;
                Atom::Role { name, count }
            }
            "including" => {
                self.expect(&TokenKind::LeftParen, "`(` after `including`")?;
                let (span, value) = self.member()?;
                self.expect(&TokenKind::RightParen, "`)` to close `including(...)`")?;
                Atom::Including(Spanned { span, value })
            }
            "owner" => {
                self.expect(&TokenKind::LeftParen, "`(` after `owner`")?;
                let of = self.expect_ident("`node` or `hold`")?;
                let owner = match of.value.as_str() {
                    "node" => Owner::Node,
                    "hold" => Owner::Hold,
                    other => {
                        return self.fail(
                            of.span,
                            format!("expected `node` or `hold`, found `{other}`"),
                        );
                    }
                };
                self.expect(&TokenKind::RightParen, "`)` to close `owner(...)`")?;
                Atom::Owner(owner)
            }
            other => {
                return self.fail(
                    word.span,
                    format!(
                        "expected a predicate (`any`, `role`, `including`, `owner`, `holder`, `forbidden` or `eval-clean`), found `{other}`"
                    ),
                );
            }
        };
        Ok(Expr::Atom(Spanned {
            span: self.join(word.span, self.previous_span()),
            value: atom,
        }))
    }

    fn count(&mut self) -> Step<u32> {
        let number = self.expect_number("a number")?;
        match number.value.parse() {
            Ok(count) => Ok(count),
            Err(_) => self.fail(
                number.span,
                format!("the number `{}` is too large", number.value),
            ),
        }
    }

    // ------------------------------------------------------------ comments

    fn take_file_header(&mut self) -> Vec<String> {
        let run = self
            .comments
            .iter()
            .take_while(|comment| comment.next == 0)
            .position(|comment| comment.blank_line_after);
        match run {
            Some(end) => self
                .comments
                .drain(..=end)
                .map(|comment| comment.text)
                .collect(),
            None => Vec::new(),
        }
    }

    fn take_comments_through(&mut self, last: usize) -> Vec<Comment> {
        let count = self
            .comments
            .iter()
            .take_while(|comment| comment.next <= last + usize::from(comment.trailing))
            .count();
        self.comments.drain(..count).collect()
    }

    fn attach_comments(&mut self, last: usize, declaration: &mut Declaration) {
        let comments = self.take_comments_through(last);
        let mut slots: Vec<(Anchor, Vec<String>)> = Vec::new();
        for comment in comments {
            let anchor = anchor_of(&comment, &self.anchors).unwrap_or(Anchor::Declaration);
            match slots.iter_mut().find(|(existing, _)| *existing == anchor) {
                Some((_, lines)) => lines.push(comment.text),
                None => slots.push((anchor, vec![comment.text])),
            }
        }
        for (anchor, lines) in slots {
            let text = join_lines(&lines);
            place(declaration, anchor, text);
        }
    }

    // ------------------------------------------------------------ recovery

    /// Skips to the end of the declaration that started at `first`: past its
    /// closing `}`, or to the next word that starts a declaration outside
    /// braces.
    fn recover(&mut self, first: usize) {
        let mut depth = 0usize;
        let mut index = first.max(self.position.min(self.tokens.len()));
        // Count the braces already consumed by the failed declaration.
        for token in &self.tokens[first..index] {
            match token.value {
                TokenKind::LeftBrace => depth += 1,
                TokenKind::RightBrace => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if index == first {
            index += 1;
        }
        while index < self.tokens.len() {
            match &self.tokens[index].value {
                TokenKind::LeftBrace => depth += 1,
                TokenKind::RightBrace if depth <= 1 => {
                    index += 1;
                    break;
                }
                TokenKind::RightBrace => depth -= 1,
                TokenKind::Ident(word)
                    if depth == 0 && DECLARATION_WORDS.contains(&word.as_str()) =>
                {
                    break;
                }
                _ => {}
            }
            index += 1;
        }
        self.position = index;
    }

    // ------------------------------------------------------------ tokens

    fn peek(&self) -> Option<&TokenKind> {
        self.peek_at(0)
    }

    fn peek_at(&self, ahead: usize) -> Option<&TokenKind> {
        self.tokens
            .get(self.position + ahead)
            .map(|token| &token.value)
    }

    fn peek_or_fail(&mut self, expected: &str) -> Step<Token> {
        if let Some(token) = self.tokens.get(self.position) {
            Ok(token.clone())
        } else {
            let span = self.current_span();
            self.fail(
                span,
                format!("expected {expected}, found the end of the file"),
            )
        }
    }

    fn at(&self, kind: &TokenKind) -> bool {
        self.peek() == Some(kind)
    }

    fn at_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(TokenKind::Ident(text)) if text == word)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        let found = self.at(kind);
        if found {
            self.position += 1;
        }
        found
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.at_word(word);
        if found {
            self.position += 1;
        }
        found
    }

    fn tags(&mut self) -> Vec<Spanned<String>> {
        let mut tags = Vec::new();
        while let Some(token) = self.tokens.get(self.position) {
            let TokenKind::Tag(name) = &token.value else {
                break;
            };
            tags.push(Spanned {
                span: token.span,
                value: name.clone(),
            });
            self.position += 1;
        }
        tags
    }

    fn expect(&mut self, kind: &TokenKind, expected: &str) -> Step<Span> {
        let token = self.peek_or_fail(expected)?;
        if &token.value == kind {
            self.position += 1;
            Ok(token.span)
        } else {
            self.fail(
                token.span,
                format!("expected {expected}, found {}", token.value.describe()),
            )
        }
    }

    fn expect_ident(&mut self, expected: &str) -> Step<Spanned<String>> {
        let token = self.peek_or_fail(expected)?;
        match token.value {
            TokenKind::Ident(text) => {
                self.position += 1;
                Ok(Spanned {
                    span: token.span,
                    value: text,
                })
            }
            other => self.fail(
                token.span,
                format!("expected {expected}, found {}", other.describe()),
            ),
        }
    }

    fn expect_number(&mut self, expected: &str) -> Step<Spanned<String>> {
        let token = self.peek_or_fail(expected)?;
        match token.value {
            TokenKind::Number(text) => {
                self.position += 1;
                Ok(Spanned {
                    span: token.span,
                    value: text,
                })
            }
            other => self.fail(
                token.span,
                format!("expected {expected}, found {}", other.describe()),
            ),
        }
    }

    fn fail<T>(&mut self, span: Span, message: impl Into<String>) -> Step<T> {
        self.errors.push(Error::new(span, message));
        Err(Bail)
    }

    /// The span of the next token, or an empty span at the end of the file.
    fn current_span(&self) -> Span {
        if let Some(token) = self.tokens.get(self.position) {
            token.span
        } else {
            Span {
                file_id: self.file_id,
                start: self.end,
                end: self.end,
            }
        }
    }

    fn previous_span(&self) -> Span {
        self.tokens[self.position - 1].span
    }

    fn join(&self, first: Span, last: Span) -> Span {
        Span {
            file_id: self.file_id,
            start: first.start,
            end: last.end,
        }
    }
}

fn mode_of(word: &str) -> Option<Mode> {
    match word {
        "objective" => Some(Mode::Objective),
        "structure" => Some(Mode::Structure),
        "bind" => Some(Mode::Bind),
        "fiat" => Some(Mode::Fiat),
        _ => None,
    }
}

fn collapse(mut operands: Vec<Expr>, combine: fn(Vec<Expr>) -> Expr) -> Expr {
    if operands.len() == 1 {
        operands.pop().expect("one operand")
    } else {
        combine(operands)
    }
}

fn anchor_of(comment: &Comment, anchors: &[AnchorRange]) -> Option<Anchor> {
    let innermost = |ranges: Vec<&AnchorRange>| {
        ranges
            .into_iter()
            .min_by_key(|range| range.last - range.first)
            .map(|range| range.anchor)
    };
    if comment.trailing {
        let previous = comment.next.checked_sub(1)?;
        return innermost(
            anchors
                .iter()
                .filter(|range| range.covers(previous))
                .collect(),
        );
    }
    innermost(
        anchors
            .iter()
            .filter(|range| range.first == comment.next)
            .collect(),
    )
    .or_else(|| {
        innermost(
            anchors
                .iter()
                .filter(|range| range.first < comment.next && comment.next <= range.last)
                .collect(),
        )
    })
}

/// Joins comment lines into one text, dropping empty lines at either end. A
/// text of empty lines only is no comment.
fn join_lines(lines: &[String]) -> Option<String> {
    let first = lines.iter().position(|line| !line.is_empty())?;
    let last = lines.iter().rposition(|line| !line.is_empty())?;
    Some(lines[first..=last].join("\n"))
}

fn place(declaration: &mut Declaration, anchor: Anchor, text: Option<String>) {
    let slot = match (&mut declaration.kind, anchor) {
        (DeclarationKind::Role(role), Anchor::Member(index)) => &mut role.members[index].comment,
        (DeclarationKind::Phases(phases), Anchor::Phase(index)) => {
            &mut phases.phases[index].comment
        }
        (DeclarationKind::Rule(rule), Anchor::Except(index)) => match &mut rule.target.value {
            Target::Nodes(selector) => &mut selector.except[index].comment,
            Target::Policy(_) => &mut declaration.comment,
        },
        (DeclarationKind::Rule(rule), Anchor::Require) => match &mut rule.require {
            Some(require) => &mut require.comment,
            None => &mut declaration.comment,
        },
        (DeclarationKind::Rule(rule), Anchor::Only) => match &mut rule.only {
            Some(only) => &mut only.comment,
            None => &mut declaration.comment,
        },
        (DeclarationKind::Rule(rule), Anchor::Filter(index)) => match &mut rule.only {
            Some(only) => &mut only.value[index].comment,
            None => &mut declaration.comment,
        },
        _ => &mut declaration.comment,
    };
    *slot = text;
}

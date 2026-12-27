//! Writing a policy tree back as text, in the layout of
//! `docs/en/design/policy-language.md` → Formatting.
//!
//! The printer lays out what the tree holds and changes nothing else: the
//! order of declarations and of lists, the nesting of expressions, and every
//! comment stay as they are. The canonical form is the same printer applied
//! to a tree that [`super::canonical`] has sorted first.

use super::ast::{
    Atom, Compare, Current, Declaration, DeclarationKind, Entry, Expr, Filter, Label, Member, Mode,
    Owner, Part, Pattern, Phases, Policy, Role, Rule, Selector, Target,
};

/// The width a line is kept to when a list or an expression can be broken.
const WIDTH: usize = 120;
const INDENT: &str = "    ";

/// Prints a whole policy. With `file_comment`, the comment at the top of the
/// file is printed too, followed by a blank line.
#[must_use]
pub fn policy(policy: &Policy, file_comment: bool) -> String {
    let mut out = String::new();
    if file_comment && let Some(comment) = &policy.comment {
        comment_lines(&mut out, "", comment);
        out.push('\n');
    }
    for (index, declaration) in policy.declarations.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&self::declaration(declaration));
    }
    out
}

/// Prints one declaration with its comment, ending with a newline.
#[must_use]
pub fn declaration(declaration: &Declaration) -> String {
    let mut out = String::new();
    if let Some(comment) = &declaration.comment {
        comment_lines(&mut out, "", comment);
    }
    match &declaration.kind {
        DeclarationKind::Role(role) => self::role(&mut out, role),
        DeclarationKind::Phases(phases) => self::phases(&mut out, phases),
        DeclarationKind::Current(Current { phase }) => {
            out.push_str("current ");
            out.push_str(&phase.value);
            out.push('\n');
        }
        DeclarationKind::Rule(rule) => self::rule(&mut out, rule),
    }
    out
}

/// The heading of a declaration: what tells it apart from every other.
#[must_use]
pub fn heading(declaration: &Declaration) -> String {
    match &declaration.kind {
        DeclarationKind::Role(role) => format!("role {}", role.name.value),
        DeclarationKind::Phases(_) => "phases".to_owned(),
        DeclarationKind::Current(_) => "current".to_owned(),
        DeclarationKind::Rule(rule) => rule_heading(rule),
    }
}

fn role(out: &mut String, role: &Role) {
    let mut opening = format!("role {}", role.name.value);
    if !role.tags.is_empty() {
        opening.push_str(" for");
    }
    for tag in &role.tags {
        opening.push_str(" #");
        opening.push_str(&tag.value);
    }
    let members: Vec<String> = role
        .members
        .iter()
        .map(|entry| member(&entry.value))
        .collect();
    braced_list(out, &opening, &role.members, &members);
}

fn phases(out: &mut String, phases: &Phases) {
    let names: Vec<String> = phases
        .phases
        .iter()
        .map(|entry| entry.value.clone())
        .collect();
    braced_list(out, "phases", &phases.phases, &names);
}

/// `<opening> { a, b }` on one line when it fits and no entry has a comment,
/// otherwise one entry per line.
fn braced_list<T>(out: &mut String, opening: &str, entries: &[Entry<T>], texts: &[String]) {
    let one_line = if texts.is_empty() {
        format!("{opening} {{ }}")
    } else {
        format!("{opening} {{ {} }}", texts.join(", "))
    };
    let commented = entries.iter().any(|entry| entry.comment.is_some());
    if !commented && one_line.len() <= WIDTH {
        out.push_str(&one_line);
        out.push('\n');
        return;
    }
    out.push_str(opening);
    out.push_str(" {\n");
    for (index, (entry, text)) in entries.iter().zip(texts).enumerate() {
        if let Some(comment) = &entry.comment {
            comment_lines(out, INDENT, comment);
        }
        out.push_str(INDENT);
        out.push_str(text);
        if index + 1 < texts.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("}\n");
}

fn rule(out: &mut String, rule: &Rule) {
    let heading = rule_heading(rule);
    let except = match &rule.target.value {
        Target::Nodes(selector) => selector.except.as_slice(),
        Target::Policy(_) => &[],
    };
    if except.iter().any(|entry| entry.comment.is_some()) {
        // The heading without its exceptions, then one exception per line.
        out.push_str(&rule_heading_without_except(rule));
        out.push_str(" except\n");
        for (index, entry) in except.iter().enumerate() {
            if let Some(comment) = &entry.comment {
                comment_lines(out, INDENT, comment);
            }
            out.push_str(INDENT);
            out.push_str(&pattern(&entry.value));
            out.push_str(if index + 1 < except.len() {
                ",\n"
            } else {
                "\n"
            });
        }
        out.push_str(&rule_heading_tail(rule));
        out.push_str("{\n");
    } else {
        out.push_str(&heading);
        out.push_str(" {\n");
    }
    if let Some(require) = &rule.require {
        if let Some(comment) = &require.comment {
            comment_lines(out, INDENT, comment);
        }
        requirement(out, &require.value);
    }
    if let Some(only) = &rule.only {
        if let Some(comment) = &only.comment {
            comment_lines(out, INDENT, comment);
        }
        let texts: Vec<String> = only
            .value
            .iter()
            .map(|entry| filter(&entry.value))
            .collect();
        let one_line = format!("{INDENT}only: {}", texts.join(", "));
        if !only.value.iter().any(|entry| entry.comment.is_some()) && one_line.len() <= WIDTH {
            out.push_str(&one_line);
            out.push('\n');
        } else {
            out.push_str(INDENT);
            out.push_str("only:\n");
            for (index, (entry, text)) in only.value.iter().zip(&texts).enumerate() {
                let indent = format!("{INDENT}{INDENT}");
                if let Some(comment) = &entry.comment {
                    comment_lines(out, &indent, comment);
                }
                out.push_str(&indent);
                out.push_str(text);
                if index + 1 < texts.len() {
                    out.push(',');
                }
                out.push('\n');
            }
        }
    }
    out.push_str("}\n");
}

fn rule_heading(rule: &Rule) -> String {
    let mut text = rule_heading_without_except(rule);
    if let Target::Nodes(selector) = &rule.target.value
        && !selector.except.is_empty()
    {
        let patterns: Vec<String> = selector
            .except
            .iter()
            .map(|entry| pattern(&entry.value))
            .collect();
        text.push_str(" except ");
        text.push_str(&patterns.join(", "));
    }
    let tail = rule_heading_tail(rule);
    if !tail.is_empty() {
        text.push(' ');
        text.push_str(tail.trim_end());
    }
    text
}

/// The label and the target, up to `except`.
fn rule_heading_without_except(rule: &Rule) -> String {
    let mut text = label(rule.label.value).to_owned();
    text.push(' ');
    match &rule.target.value {
        Target::Policy(part) => {
            text.push_str("policy");
            if let Some(part) = part {
                text.push(' ');
                text.push_str(&self::part(part));
            }
        }
        Target::Nodes(selector) => text.push_str(&selector_head(selector)),
    }
    text
}

/// `held` and `when`, each followed by a space, or nothing.
fn rule_heading_tail(rule: &Rule) -> String {
    let mut text = String::new();
    if !rule.held.is_empty() {
        text.push_str("held");
        for tag in &rule.held {
            text.push_str(" #");
            text.push_str(&tag.value);
        }
        text.push(' ');
    }
    if let Some(when) = &rule.when {
        text.push_str("when phase ");
        text.push_str(compare(when.value.compare));
        text.push(' ');
        text.push_str(&when.value.phase.value);
        text.push(' ');
    }
    text
}

/// A selector as the heading of a rule writes it, `except` included.
#[must_use]
pub fn selector(selector: &Selector) -> String {
    let mut text = selector_head(selector);
    if !selector.except.is_empty() {
        let patterns: Vec<String> = selector
            .except
            .iter()
            .map(|entry| pattern(&entry.value))
            .collect();
        text.push_str(" except ");
        text.push_str(&patterns.join(", "));
    }
    text
}

fn selector_head(selector: &Selector) -> String {
    let mut text = String::new();
    if let Some(mode) = &selector.mode {
        text.push_str(self::mode(mode.value));
        text.push(' ');
    }
    text.push_str(&pattern(&selector.pattern.value));
    for tag in &selector.tags {
        text.push_str(" #");
        text.push_str(&tag.value);
    }
    text
}

fn part(part: &Part) -> String {
    match part {
        Part::Role(None) => "role *".to_owned(),
        Part::Role(Some(name)) => format!("role {name}"),
        Part::Phases => "phases".to_owned(),
        Part::Current => "current".to_owned(),
        Part::List => "list".to_owned(),
        Part::Rule { pattern, tags } => {
            let mut text = "rule".to_owned();
            if let Some(pattern) = pattern {
                text.push(' ');
                text.push_str(&self::pattern(pattern));
            }
            for tag in tags {
                text.push_str(" #");
                text.push_str(tag);
            }
            text
        }
    }
}

/// `require: ...`, on one line when it fits; otherwise broken before each
/// `or`, and an operand that still does not fit before each `and`.
fn requirement(out: &mut String, expr: &Expr) {
    let one_line = format!("{INDENT}require: {}", self::expr(expr));
    if one_line.len() <= WIDTH {
        out.push_str(&one_line);
        out.push('\n');
        return;
    }
    let continuation = format!("{INDENT}{INDENT}");
    let operands: Vec<&Expr> = match expr {
        Expr::Or(operands) => operands.iter().collect(),
        other => vec![other],
    };
    for (index, operand) in operands.iter().enumerate() {
        let lead = if index == 0 {
            format!("{INDENT}require: ")
        } else {
            format!("{continuation}or ")
        };
        let text = operand_in_or(operand);
        if lead.len() + text.len() <= WIDTH {
            out.push_str(&lead);
            out.push_str(&text);
            out.push('\n');
            continue;
        }
        if let Expr::And(conjuncts) = operand {
            for (position, conjunct) in conjuncts.iter().enumerate() {
                if position == 0 {
                    out.push_str(&lead);
                } else {
                    out.push_str(&continuation);
                    out.push_str(INDENT);
                    out.push_str("and ");
                }
                out.push_str(&operand_in_and(conjunct));
                out.push('\n');
            }
        } else {
            out.push_str(&lead);
            out.push_str(&text);
            out.push('\n');
        }
    }
}

/// An expression on one line, with parentheses around every compound operand
/// of a compound expression, so that the nesting written is kept.
#[must_use]
pub fn expr(expr: &Expr) -> String {
    match expr {
        Expr::Or(operands) => operands
            .iter()
            .map(operand_in_or)
            .collect::<Vec<_>>()
            .join(" or "),
        Expr::And(operands) => operands
            .iter()
            .map(operand_in_and)
            .collect::<Vec<_>>()
            .join(" and "),
        Expr::Atom(atom) => self::atom(&atom.value),
    }
}

fn operand_in_or(expr: &Expr) -> String {
    match expr {
        // `and` binds tighter, so a conjunction needs no parentheses here.
        Expr::And(_) => self::expr(expr),
        Expr::Or(_) => format!("({})", self::expr(expr)),
        Expr::Atom(atom) => self::atom(&atom.value),
    }
}

fn operand_in_and(expr: &Expr) -> String {
    match expr {
        Expr::Or(_) | Expr::And(_) => format!("({})", self::expr(expr)),
        Expr::Atom(atom) => self::atom(&atom.value),
    }
}

/// A predicate as written, such as `role(chief, 2)`.
#[must_use]
pub fn atom(atom: &Atom) -> String {
    match atom {
        Atom::Any(count) => format!("any({count})"),
        Atom::Role { name, count: None } => format!("role({name})"),
        Atom::Role {
            name,
            count: Some(count),
        } => format!("role({name}, {count})"),
        Atom::Including(member) => format!("including({})", self::member(&member.value)),
        Atom::Owner(Owner::Node) => "owner(node)".to_owned(),
        Atom::Owner(Owner::Hold) => "owner(hold)".to_owned(),
        Atom::Holder => "holder".to_owned(),
        Atom::Forbidden => "forbidden".to_owned(),
        Atom::EvalClean => "eval-clean".to_owned(),
    }
}

/// A filter as written in `only:`.
#[must_use]
pub fn filter(filter: &Filter) -> String {
    match filter {
        Filter::Fresh(None) => "fresh".to_owned(),
        Filter::Fresh(Some(phase)) => format!("fresh({phase})"),
        Filter::Signed => "signed".to_owned(),
        Filter::Frontend(names) => format!("frontend({})", names.join(", ")),
    }
}

/// A member: an identifier where the name is one, a string otherwise, or
/// `id(<provider>:<number>)`.
#[must_use]
pub fn member(member: &Member) -> String {
    match member {
        Member::Name(name) if is_identifier(name) => name.clone(),
        Member::Name(name) => format!("\"{name}\""),
        Member::Account { provider, number } => format!("id({provider}:{number})"),
    }
}

/// A pattern as written: `*`, the id, or the namespace with `::*`.
#[must_use]
pub fn pattern(pattern: &Pattern) -> String {
    match pattern {
        Pattern::All => "*".to_owned(),
        Pattern::Id(id) => id.clone(),
        Pattern::Namespace(namespace) => format!("{namespace}::*"),
    }
}

/// A label as written: `accept`, `resolved`, `release` or `hold`.
#[must_use]
pub fn label(label: Label) -> &'static str {
    match label {
        Label::Accept => "accept",
        Label::Resolved => "resolved",
        Label::Release => "release",
        Label::Hold => "hold",
    }
}

fn mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Objective => "objective",
        Mode::Structure => "structure",
        Mode::Bind => "bind",
        Mode::Fiat => "fiat",
    }
}

/// A comparison of `when` as written, such as `>=`.
#[must_use]
pub fn compare(compare: Compare) -> &'static str {
    match compare {
        Compare::Less => "<",
        Compare::LessEqual => "<=",
        Compare::Equal => "==",
        Compare::GreaterEqual => ">=",
        Compare::Greater => ">",
    }
}

fn comment_lines(out: &mut String, indent: &str, comment: &str) {
    for line in comment.split('\n') {
        out.push_str(indent);
        if line.is_empty() {
            out.push_str("//\n");
        } else {
            out.push_str("// ");
            out.push_str(line);
            out.push('\n');
        }
    }
}

fn is_identifier(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

//! What `inka check` reports about a policy (`docs/en/design/policy-language.md`
//! → What `inka check` reports).
//!
//! A policy that parses can still name a role it does not declare, a phase
//! `phases` does not list, or ask for a predicate its label cannot answer.
//! Each such mistake is an error at its place, so that it is found when the
//! policy is written and not when a target is evaluated. What is merely
//! suspicious — a selector that selects nothing, a tag no node carries, a
//! role no rule asks for — is a warning: the argument may not have caught up
//! with the policy yet.
//!
//! The syntax errors and the errors in `phases` and `current` are the
//! loader's (`policy::parse`, `policy::phases`); a project whose policy has
//! one does not load, so this pass sees a policy that parses.

use std::collections::{HashMap, HashSet};

use crate::ast::Block;
use crate::deadline::listing;
use crate::manifest::PhasesSection;
use crate::record::v2::Frontend;
use crate::source::{Diagnostics, Error, Span, Spanned, Warning};

use super::ast::{
    Atom, DeclarationKind, Expr, Filter, Label, Member, Owner, Part, Pattern, Policy, Role, Rule,
    Selector, Target,
};
use super::{canonical, print, select};

/// Every front end `frontend(...)` can name, in the order the design lists
/// them.
const FRONTENDS: [Frontend; 4] = [
    Frontend::Browser,
    Frontend::Serve,
    Frontend::Review,
    Frontend::ReviewArgs,
];

/// The errors and warnings of `policy` against the argument's `blocks` and
/// the project's `phases`, each at its place in the policy file.
#[must_use]
pub fn check<D>(policy: &Policy, blocks: &[Block<D>], phases: &PhasesSection) -> Diagnostics {
    let mut checker = Checker {
        roles: HashMap::new(),
        blocks,
        phases,
        asked: HashSet::new(),
        selector_tags: policy
            .declarations
            .iter()
            .filter_map(|declaration| match &declaration.kind {
                DeclarationKind::Rule(rule) => match &rule.target.value {
                    Target::Nodes(selector) => Some(selector),
                    Target::Policy(_) => None,
                },
                _ => None,
            })
            .flat_map(|selector| selector.tags.iter().map(|tag| tag.value.as_str()))
            .collect(),
        owner_asked: false,
        found: Diagnostics::new(),
    };
    for declaration in &policy.declarations {
        if let DeclarationKind::Role(role) = &declaration.kind {
            checker.declare(role);
        }
    }
    let mut headings = HashSet::new();
    for declaration in &policy.declarations {
        if let DeclarationKind::Rule(rule) = &declaration.kind {
            let heading = canonical::heading(declaration);
            if !headings.insert(heading.clone()) {
                checker.error(
                    heading_span(rule),
                    format!("a rule with the heading `{heading}` is declared more than once"),
                );
            }
            checker.rule(rule);
        }
    }
    checker.unasked_roles(policy);
    checker.found
}

struct Checker<'a, D> {
    /// Each role by name, the first declaration of a name.
    roles: HashMap<&'a str, &'a Role>,
    blocks: &'a [Block<D>],
    phases: &'a PhasesSection,
    /// The roles some `role(...)` asks for.
    asked: HashSet<&'a str>,
    /// Every tag the selector of some rule names, which an
    /// `accept policy rule #tag` selects rules by.
    selector_tags: HashSet<&'a str>,
    /// Whether some rule asks for `owner(...)`.
    owner_asked: bool,
    found: Diagnostics,
}

impl<'a, D> Checker<'a, D> {
    fn error(&mut self, span: Span, message: String) {
        self.found.errors.push(Error::new(span, message));
    }

    fn warning(&mut self, span: Span, message: String) {
        self.found.warnings.push(Warning::new(span, message));
    }

    fn declare(&mut self, role: &'a Role) {
        for tag in &role.tags {
            self.tag(tag);
        }
        let name = role.name.value.as_str();
        if self.roles.contains_key(name) {
            self.error(
                role.name.span,
                format!("role `{name}` is declared more than once"),
            );
        } else {
            self.roles.insert(name, role);
        }
    }

    /// The message for a role `role` names that is not declared.
    fn unknown_role(&self, name: &str, in_what: &str) -> String {
        let mut declared: Vec<String> = self.roles.keys().map(|&name| name.to_owned()).collect();
        if declared.is_empty() {
            return format!("unknown role `{name}` in {in_what}; the policy declares no role");
        }
        declared.sort();
        format!(
            "unknown role `{name}` in {in_what}; the policy declares {}",
            listing(&declared)
        )
    }

    /// The message for a phase that `phases` does not list, written as
    /// `written`.
    fn unknown_phase(&self, phase: &str, written: &str, in_what: &str) -> String {
        if self.phases.is_empty() {
            format!(
                "`{written}` names a phase, and the policy has none: the phases are declared by \
                 `phases` and `current`"
            )
        } else {
            format!(
                "unknown phase `{phase}` in {in_what}; the `phases` of the policy lists {}",
                listing(&self.phases.order)
            )
        }
    }

    fn knows_phase(&self, phase: &str) -> bool {
        self.phases.order.iter().any(|known| known == phase)
    }

    fn rule(&mut self, rule: &'a Rule) {
        let label = rule.label.value;
        let on_policy = matches!(rule.target.value, Target::Policy(_));
        match &rule.target.value {
            Target::Policy(Some(Part::Role(Some(name)))) => {
                if !self.roles.contains_key(name.as_str()) {
                    let message = self.unknown_role(name, &format!("`policy role {name}`"));
                    self.error(rule.target.span, message);
                }
            }
            Target::Policy(Some(Part::Rule { tags, .. })) => {
                for tag in tags {
                    if !self.selector_tags.contains(tag.as_str()) {
                        self.warning(
                            rule.target.span,
                            format!(
                                "no rule's selector names the tag `#{tag}`, so `policy rule` \
                                 selects no rule by it"
                            ),
                        );
                    }
                }
            }
            Target::Policy(_) => {}
            Target::Nodes(selector) => self.selector(selector),
        }
        if let (Some(first), Some(last)) = (rule.held.first(), rule.held.last())
            && label != Label::Release
        {
            self.error(
                join(first.span, last.span),
                "only a `release` rule can select holds by `held`".to_owned(),
            );
        }
        if let Some(when) = &rule.when {
            if on_policy {
                self.error(
                    when.span,
                    "a rule on the policy cannot have `when`: it applies to every version"
                        .to_owned(),
                );
            }
            let phase = &when.value.phase;
            if !self.knows_phase(&phase.value) {
                let written = format!(
                    "when phase {} {}",
                    print::compare(when.value.compare),
                    phase.value
                );
                let message = self.unknown_phase(&phase.value, &written, "`when`");
                self.error(phase.span, message);
            }
        }
        match (&rule.require, label) {
            (Some(require), Label::Hold) => self.error(
                require.span,
                "a `hold` rule has no `require:`: it filters the holds with `only:`".to_owned(),
            ),
            (Some(require), _) => self.expr(&require.value, label, on_policy),
            (None, Label::Hold) => {}
            (None, _) => self.error(
                heading_span(rule),
                format!("{} needs `require:`", a_rule(label)),
            ),
        }
        if let Some(only) = &rule.only {
            for entry in &only.value {
                self.filter(&entry.value, entry.span);
            }
        }
    }

    fn expr(&mut self, expr: &'a Expr, label: Label, on_policy: bool) {
        let atom = match expr {
            Expr::Or(operands) | Expr::And(operands) => {
                for operand in operands {
                    self.expr(operand, label, on_policy);
                }
                return;
            }
            Expr::Atom(atom) => atom,
        };
        let span = atom.span;
        let written = print::atom(&atom.value);
        match &atom.value {
            Atom::Any(0) | Atom::Role { count: Some(0), .. } => {
                self.error(
                    span,
                    format!("`{written}` asks for no reviewer; a count is at least 1"),
                );
            }
            Atom::Holder | Atom::Owner(Owner::Hold) if label != Label::Release => {
                self.error(
                    span,
                    format!("only a `release` rule can ask for `{written}`"),
                );
            }
            Atom::Owner(Owner::Node) if on_policy => {
                self.error(
                    span,
                    format!(
                        "a rule on the policy cannot ask for `{written}`: a part of the policy \
                         carries no tag"
                    ),
                );
            }
            _ => {}
        }
        match &atom.value {
            Atom::Role { name, count } => {
                let Some(role) = self.roles.get(name.as_str()) else {
                    let message = self.unknown_role(name, &format!("`{written}`"));
                    self.error(span, message);
                    return;
                };
                self.asked.insert(name);
                let members = member_count(role);
                // `role(r)` is `role(r, 1)`.
                let count = count.unwrap_or(1);
                if usize::try_from(count).is_ok_and(|count| count > members) {
                    self.warning(
                        span,
                        format!(
                            "`{written}` asks for {} of role `{name}`, which has {}",
                            reviewers(count),
                            members_count(members)
                        ),
                    );
                }
            }
            Atom::Owner(owner) => {
                self.owner_asked = true;
                let allowed = match owner {
                    Owner::Node => !on_policy,
                    Owner::Hold => label == Label::Release,
                };
                if allowed && self.roles.values().all(|role| role.tags.is_empty()) {
                    self.warning(
                        span,
                        format!(
                            "`{written}` is never met: no role is in charge of a tag \
                             (`role <name> for #tag ...`)"
                        ),
                    );
                }
            }
            Atom::Any(_) | Atom::Including(_) | Atom::Holder | Atom::Forbidden => {}
        }
    }

    fn filter(&mut self, filter: &Filter, span: Span) {
        match filter {
            Filter::Fresh(Some(phase)) if !self.knows_phase(phase) => {
                let written = format!("fresh({phase})");
                let message = self.unknown_phase(phase, &written, "`fresh(...)`");
                self.error(span, message);
            }
            Filter::Frontend(names) => {
                for name in names {
                    if !FRONTENDS.iter().any(|known| known.name() == name) {
                        let known: Vec<String> = FRONTENDS
                            .iter()
                            .map(|known| known.name().to_owned())
                            .collect();
                        self.error(
                            span,
                            format!(
                                "unknown front end `{name}` in `frontend(...)`; the front ends \
                                 are {}",
                                listing(&known)
                            ),
                        );
                    }
                }
            }
            Filter::Fresh(_) | Filter::Signed => {}
        }
    }

    /// Warns of a selector that selects no node. A tag no node carries and an
    /// id no node has are reported at their place; the selector as a whole
    /// is reported only when each of its parts names something that exists,
    /// so that one typo is one warning.
    fn selector(&mut self, selector: &Selector) {
        let mut named_missing = false;
        for tag in &selector.tags {
            named_missing |= !self.tag(tag);
        }
        if let Pattern::Id(id) = &selector.pattern.value
            && !self.has_node(&selector.pattern.value)
        {
            named_missing = true;
            self.warning(
                selector.pattern.span,
                format!("the selector names `{id}`, and no node has that id"),
            );
        }
        // What the selector selects before `except` takes anything out.
        let rest = Selector {
            except: Vec::new(),
            ..selector.clone()
        };
        for entry in &selector.except {
            let Pattern::Id(id) = &entry.value else {
                continue;
            };
            if !self.has_node(&entry.value) {
                self.warning(
                    entry.span,
                    format!("`except` names `{id}`, and no node has that id"),
                );
            } else if !named_missing
                && !self.blocks.iter().any(|block| {
                    select::selects(&rest, block)
                        && select::matches(&entry.value, &block.common().id.value)
                })
            {
                self.warning(
                    entry.span,
                    format!(
                        "`except` names `{id}`, which the rest of the selector `{}` does not \
                         select, so it takes out nothing",
                        print::selector(&rest)
                    ),
                );
            }
        }
        if !named_missing
            && !self
                .blocks
                .iter()
                .any(|block| select::selects(selector, block))
        {
            let span = selector.except.last().map_or_else(
                || {
                    selector
                        .tags
                        .last()
                        .map_or(selector.pattern.span, |tag| tag.span)
                },
                |entry| entry.span,
            );
            let start = selector
                .mode
                .as_ref()
                .map_or(selector.pattern.span, |mode| mode.span);
            self.warning(
                join(start, span),
                format!(
                    "the selector `{}` matches no node",
                    print::selector(selector)
                ),
            );
        }
    }

    /// Warns of a tag that no node carries, and says whether some node
    /// carries it.
    fn tag(&mut self, tag: &Spanned<String>) -> bool {
        let carried = self.blocks.iter().any(|block| {
            block
                .common()
                .tags
                .iter()
                .any(|carried| carried.value == tag.value)
        });
        if !carried {
            self.warning(
                tag.span,
                format!("no node carries the tag `#{}`", tag.value),
            );
        }
        carried
    }

    fn has_node(&self, pattern: &Pattern) -> bool {
        self.blocks
            .iter()
            .any(|block| select::matches(pattern, &block.common().id.value))
    }

    /// Warns of each role that no rule asks for. A role is asked for by a
    /// `role(...)`, and, when it is in charge of a tag, by any `owner(...)`.
    /// Naming a role as a part of the policy, `accept policy role <name>`,
    /// says who accepts its declaration and asks nothing of it, so it is no
    /// use.
    fn unasked_roles(&mut self, policy: &'a Policy) {
        for declaration in &policy.declarations {
            let DeclarationKind::Role(role) = &declaration.kind else {
                continue;
            };
            let name = role.name.value.as_str();
            let first = self
                .roles
                .get(name)
                .is_some_and(|declared| std::ptr::eq(*declared, role));
            let asked = self.asked.contains(name) || (self.owner_asked && !role.tags.is_empty());
            if first && !asked {
                self.warning(role.name.span, format!("no rule asks for role `{name}`"));
            }
        }
    }
}

/// The span of a rule's heading: from its label to the end of its target,
/// `held` or `when`, whichever comes last.
fn heading_span(rule: &Rule) -> Span {
    let mut end = rule.target.span;
    if let Some(last) = rule.held.last() {
        end = last.span;
    }
    if let Some(when) = &rule.when {
        end = when.span;
    }
    join(rule.label.span, end)
}

fn join(first: Span, last: Span) -> Span {
    Span {
        file_id: first.file_id,
        start: first.start,
        end: last.end,
    }
}

/// A label with its article, as a message names a rule by it.
fn a_rule(label: Label) -> &'static str {
    match label {
        Label::Accept => "an `accept` rule",
        Label::Resolved => "a `resolved` rule",
        Label::Release => "a `release` rule",
        Label::Hold => "a `hold` rule",
    }
}

/// `n reviewers`, or `1 reviewer`.
fn reviewers(count: u32) -> String {
    match count {
        1 => "1 reviewer".to_owned(),
        n => format!("{n} reviewers"),
    }
}

fn members_count(members: usize) -> String {
    match members {
        0 => "no member".to_owned(),
        1 => "1 member".to_owned(),
        n => format!("{n} members"),
    }
}

/// The number of members of `role`: each member named by name, since a name
/// may be held by more than one account, and each distinct account named by
/// `id(...)` once, since it is one reviewer however often it is written.
fn member_count(role: &Role) -> usize {
    let mut accounts = HashSet::new();
    role.members
        .iter()
        .filter(|member| match &member.value {
            Member::Name(_) => true,
            Member::Account { provider, number } => accounts.insert((provider, number)),
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::lexer::Lexer;
    use crate::parser::parse as parse_argument;
    use crate::policy::{parse, phases};
    use crate::source::SourceMap;

    /// A node of every mode, tagged `#power` or `#thermal`; `bus` is put
    /// under the namespace `power`.
    const ARGUMENT: &str = "\
objective root #power {
  ```
  r
  ```
  supporters: power::bus, heritage
}

structure heritage #thermal {
  ```
  h
  ```
  supporters: cell
}

bind cell #power {
  ```
  c
  ```
  test: \"tests/c.rs::c\"
}

fiat bus #power {
  ```
  b
  ```
}
";

    /// The roles and phases most tests need, before the rules under test.
    const PREAMBLE: &str = "\
role chief { dave }
role power-lead for #power { alice, bob }
phases { draft, pdr, cdr }
current pdr
accept policy { require: role(chief) }
accept * { require: role(power-lead, 2) }
";

    /// One finding: whether it is an error, its message, and the text its
    /// span covers in the policy.
    #[derive(Debug, PartialEq, Eq)]
    struct Finding {
        error: bool,
        message: String,
        at: String,
    }

    /// Checks `policy` against `ARGUMENT`.
    fn check_policy(policy: &str) -> Vec<Finding> {
        let mut map = SourceMap::new();
        let argument_id = map.add_file("a.inka".into(), ARGUMENT.to_owned());
        let tokens = Lexer::new(argument_id, ARGUMENT).lex().expect("lexes");
        let mut parsed = parse_argument(argument_id, &tokens);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        // `bus` is in the file `power.inka`, as the loader would put it.
        for block in &mut parsed.blocks {
            if block.common().id.value == "bus" {
                block.qualify("power");
            }
        }
        let policy_id = map.add_file("p.inkapolicy".into(), policy.to_owned());
        let parse = parse(policy_id, policy);
        assert!(parse.errors.is_empty(), "{:?}", parse.errors);
        let phases = phases(&parse.policy).expect("the phases are declared well");

        let found = check(&parse.policy, &parsed.blocks, &phases);

        let at = |span: Option<Span>| {
            let span = span.expect("every finding has a place");
            assert_eq!(span.file_id, policy_id);
            policy[span.start..span.end].to_owned()
        };
        let errors = found.errors.iter().map(|error| Finding {
            error: true,
            message: error.message.clone(),
            at: at(error.span),
        });
        let warnings = found.warnings.iter().map(|warning| Finding {
            error: false,
            message: warning.message.clone(),
            at: at(warning.span),
        });
        errors.chain(warnings).collect()
    }

    /// Checks `PREAMBLE` and `rules`.
    fn check_rules(rules: &str) -> Vec<Finding> {
        check_policy(&format!("{PREAMBLE}{rules}"))
    }

    fn error(message: &str, at: &str) -> Finding {
        Finding {
            error: true,
            message: message.to_owned(),
            at: at.to_owned(),
        }
    }

    fn warning(message: &str, at: &str) -> Finding {
        Finding {
            error: false,
            message: message.to_owned(),
            at: at.to_owned(),
        }
    }

    #[test]
    fn a_policy_whose_names_all_exist_has_no_finding() {
        // Arrange, Act
        let found = check_rules(
            "\
accept structure * #thermal { require: any(2) and role(chief) }
accept * #power except power::bus { require: any(1) }
resolved * #power when phase >= cdr {
    require: role(power-lead) or owner(node)
    only: fresh(cdr), signed, frontend(browser, serve, review, review-args)
}
release * held #power { require: holder or owner(node) or owner(hold) }
hold * #power { only: signed }
accept policy role chief { require: role(chief) }
accept policy rule #power { require: role(chief) }
",
        );

        // Assert
        assert_eq!(found, []);
    }

    // ------------------------------------------------------------ errors

    #[test]
    fn a_role_that_is_not_declared_is_an_error_at_the_predicate() {
        // Arrange, Act
        let found = check_rules("accept fiat * { require: role(chef) }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "unknown role `chef` in `role(chef)`; the policy declares `chief`, `power-lead`",
                "role(chef)"
            )]
        );
    }

    #[test]
    fn a_role_that_is_not_declared_is_an_error_where_a_rule_on_the_policy_names_it() {
        // Arrange, Act
        let found = check_rules("accept policy role chef { require: role(chief) }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "unknown role `chef` in `policy role chef`; the policy declares `chief`, \
                 `power-lead`",
                "policy role chef"
            )]
        );
    }

    #[test]
    fn a_role_in_a_policy_without_roles_is_an_error_that_says_so() {
        // Arrange, Act
        let found = check_policy("accept * { require: role(chief) }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "unknown role `chief` in `role(chief)`; the policy declares no role",
                "role(chief)"
            )]
        );
    }

    #[test]
    fn a_role_declared_twice_is_an_error_at_the_second_name() {
        // Arrange, Act
        let found = check_rules("role chief { erin }\n");

        // Assert
        assert_eq!(
            found,
            [error("role `chief` is declared more than once", "chief")]
        );
    }

    #[test]
    fn a_phase_phases_does_not_list_is_an_error_in_when_and_in_fresh() {
        // Arrange, Act
        let found =
            check_rules("accept fiat * when phase >= qual { require: any(1) only: fresh(cdx) }\n");

        // Assert
        assert_eq!(
            found,
            [
                error(
                    "unknown phase `qual` in `when`; the `phases` of the policy lists `draft`, \
                     `pdr`, `cdr`",
                    "qual"
                ),
                error(
                    "unknown phase `cdx` in `fresh(...)`; the `phases` of the policy lists \
                     `draft`, `pdr`, `cdr`",
                    "fresh(cdx)"
                ),
            ]
        );
    }

    #[test]
    fn a_phase_in_a_policy_without_phases_is_an_error_that_says_so() {
        // Arrange, Act
        let found = check_policy("accept * when phase >= cdr { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "`when phase >= cdr` names a phase, and the policy has none: the phases are \
                 declared by `phases` and `current`",
                "cdr"
            )]
        );
    }

    #[test]
    fn holder_and_owner_hold_outside_a_release_rule_are_errors() {
        // Arrange, Act
        let found = check_rules("resolved * { require: holder or owner(hold) }\n");

        // Assert
        assert_eq!(
            found,
            [
                error("only a `release` rule can ask for `holder`", "holder"),
                error(
                    "only a `release` rule can ask for `owner(hold)`",
                    "owner(hold)"
                ),
            ]
        );
    }

    #[test]
    fn held_outside_a_release_rule_is_an_error_at_its_tags() {
        // Arrange, Act: a `hold` rule filters holds by `only:`, not by `held`.
        let found = check_rules("hold * held #power #thermal { only: signed }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "only a `release` rule can select holds by `held`",
                "#power #thermal"
            )]
        );
    }

    #[test]
    fn owner_held_and_when_in_a_rule_on_the_policy_are_errors() {
        // Arrange, Act
        let found = check_rules(
            "accept policy current held #power when phase >= cdr { require: owner(node) or owner(hold) }\n",
        );

        // Assert
        assert_eq!(
            found,
            [
                error("only a `release` rule can select holds by `held`", "#power"),
                error(
                    "a rule on the policy cannot have `when`: it applies to every version",
                    "when phase >= cdr"
                ),
                error(
                    "a rule on the policy cannot ask for `owner(node)`: a part of the policy \
                     carries no tag",
                    "owner(node)"
                ),
                error(
                    "only a `release` rule can ask for `owner(hold)`",
                    "owner(hold)"
                ),
            ]
        );
    }

    #[test]
    fn require_in_a_hold_rule_is_an_error_at_the_property() {
        // Arrange, Act
        let found = check_rules("hold * #power { require: any(1) only: signed }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "a `hold` rule has no `require:`: it filters the holds with `only:`",
                "require: any(1)"
            )]
        );
    }

    #[test]
    fn a_rule_other_than_hold_without_require_is_an_error_at_its_heading() {
        // Arrange, Act
        let found = check_rules("release * held #power { only: signed }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "a `release` rule needs `require:`",
                "release * held #power"
            )]
        );
    }

    #[test]
    fn two_rules_with_the_same_heading_are_an_error_at_the_second() {
        // Arrange, Act: the tags are in another order, and the heading is the
        // same.
        let found = check_rules(
            "\
accept * #power #thermal { require: any(1) }
accept * #thermal #power { require: any(2) }
",
        );

        // Assert: and the selector selects nothing, once.
        assert_eq!(
            found,
            [
                error(
                    "a rule with the heading `accept * #power #thermal` is declared more than \
                     once",
                    "accept * #thermal #power"
                ),
                warning(
                    "the selector `* #power #thermal` matches no node",
                    "* #power #thermal"
                ),
                warning(
                    "the selector `* #thermal #power` matches no node",
                    "* #thermal #power"
                ),
            ]
        );
    }

    #[test]
    fn rules_that_differ_in_when_or_held_have_different_headings() {
        // Arrange, Act
        let found = check_rules(
            "\
release * { require: holder }
release * held #power { require: holder }
release * when phase >= cdr { require: holder }
",
        );

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn an_unknown_front_end_is_an_error_at_the_filter() {
        // Arrange, Act
        let found = check_rules("accept fiat * { require: any(1) only: frontend(serve, web) }\n");

        // Assert
        assert_eq!(
            found,
            [error(
                "unknown front end `web` in `frontend(...)`; the front ends are `browser`, \
                 `serve`, `review`, `review-args`",
                "frontend(serve, web)"
            )]
        );
    }

    #[test]
    fn a_count_below_one_is_an_error_at_the_predicate() {
        // Arrange, Act
        let found = check_rules("accept fiat * { require: any(0) or role(chief, 0) }\n");

        // Assert
        assert_eq!(
            found,
            [
                error(
                    "`any(0)` asks for no reviewer; a count is at least 1",
                    "any(0)"
                ),
                error(
                    "`role(chief, 0)` asks for no reviewer; a count is at least 1",
                    "role(chief, 0)"
                ),
            ]
        );
    }

    // ------------------------------------------------------------ warnings

    #[test]
    fn a_selector_that_matches_no_node_is_a_warning_at_the_selector() {
        // Arrange, Act: there is a fiat and a `#thermal` node, but no
        // `#thermal` fiat.
        let found = check_rules("accept fiat * #thermal except root { require: any(1) }\n");

        // Assert: the selector as a whole, and the `except` that takes out
        // nothing even from that.
        assert_eq!(
            found,
            [
                warning(
                    "`except` names `root`, which the rest of the selector `fiat * #thermal` \
                     does not select, so it takes out nothing",
                    "root"
                ),
                warning(
                    "the selector `fiat * #thermal except root` matches no node",
                    "fiat * #thermal except root"
                ),
            ]
        );
    }

    #[test]
    fn an_id_no_node_has_is_a_warning_at_the_pattern() {
        // Arrange, Act: `bus` is `power::bus`.
        let found = check_rules("accept bus { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "the selector names `bus`, and no node has that id",
                "bus"
            )]
        );
    }

    #[test]
    fn an_except_pattern_no_node_has_is_a_warning_at_the_pattern() {
        // Arrange, Act
        let found = check_rules("accept * except heritage_bus, cell { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "`except` names `heritage_bus`, and no node has that id",
                "heritage_bus"
            )]
        );
    }

    #[test]
    fn a_tag_no_node_carries_is_a_warning_at_the_tag() {
        // Arrange, Act: the typo is reported, not the selector it empties.
        let found = check_rules("accept * #powr { require: any(1) }\n");

        // Assert
        assert_eq!(found, [warning("no node carries the tag `#powr`", "#powr")]);
    }

    #[test]
    fn an_except_pattern_the_rest_of_the_selector_does_not_select_is_a_warning() {
        // Arrange, Act: `heritage` is a node, but no `#power` one.
        let found = check_rules("accept * #power except heritage { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "`except` names `heritage`, which the rest of the selector `* #power` does not \
                 select, so it takes out nothing",
                "heritage"
            )]
        );
    }

    #[test]
    fn an_except_pattern_of_another_mode_is_a_warning() {
        // Arrange, Act: `cell` carries `#power`, and is a bind.
        let found = check_rules("accept fiat * #power except cell { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "`except` names `cell`, which the rest of the selector `fiat * #power` does not \
                 select, so it takes out nothing",
                "cell"
            )]
        );
    }

    #[test]
    fn a_tag_no_node_carries_after_for_in_a_role_is_a_warning_at_the_tag() {
        // Arrange, Act: the role is asked for, so the tag is the one finding.
        let found = check_rules(
            "role thermal-lead for #thermal #thermall { carol }\n\
             accept fiat * { require: role(thermal-lead) }\n",
        );

        // Assert
        assert_eq!(
            found,
            [warning("no node carries the tag `#thermall`", "#thermall")]
        );
    }

    #[test]
    fn a_tag_of_a_policy_part_no_selector_names_is_a_warning_at_the_part() {
        // Arrange, Act: `#thermal` is carried by a node, but no rule selects
        // by it.
        let found = check_rules("accept policy rule * #thermal { require: role(chief) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "no rule's selector names the tag `#thermal`, so `policy rule` selects no rule \
                 by it",
                "policy rule * #thermal"
            )]
        );
    }

    #[test]
    fn tags_after_held_are_not_checked_against_the_nodes() {
        // Arrange, Act: a hold keeps the tags its node had when it was
        // recorded.
        let found = check_rules("release * held #retired { require: holder }\n");

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn a_role_named_only_as_a_part_of_the_policy_is_a_role_no_rule_asks_for() {
        // Arrange, Act
        let found = check_rules(
            "role safety { erin }\naccept policy role safety { require: role(chief) }\n",
        );

        // Assert
        assert_eq!(found, [warning("no rule asks for role `safety`", "safety")]);
    }

    #[test]
    fn a_role_no_rule_asks_for_is_a_warning_at_its_name() {
        // Arrange, Act
        let found = check_rules("role safety { erin }\n");

        // Assert
        assert_eq!(found, [warning("no rule asks for role `safety`", "safety")]);
    }

    #[test]
    fn a_role_in_charge_of_a_tag_is_asked_for_by_owner() {
        // Arrange, Act: `thermal-lead` is named by no `role(...)`.
        let found = check_rules(
            "role thermal-lead for #thermal { carol }\nresolved * { require: owner(node) }\n",
        );

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn an_account_named_twice_is_one_member() {
        // Arrange, Act: `role(twice, 2)` can be met by one reviewer only.
        let found = check_policy(
            "role twice { id(github:7), id(github:7) }\n\
             accept policy { require: any(1) }\n\
             accept * { require: role(twice, 2) }\n",
        );

        // Assert
        assert_eq!(
            found,
            [warning(
                "`role(twice, 2)` asks for 2 reviewers of role `twice`, which has 1 member",
                "role(twice, 2)"
            )]
        );
    }

    #[test]
    fn two_accounts_and_two_names_are_counted_each() {
        // Arrange, Act: two accounts, and a name written twice, which may be
        // held by two accounts.
        let found = check_policy(
            "role pair { id(github:7), id(github:8) }\nrole named { erin, erin }\n\
             accept policy { require: any(1) }\n\
             accept * { require: role(pair, 2) and role(named, 2) }\n",
        );

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn a_role_asked_for_without_a_count_is_asked_for_one_reviewer() {
        // Arrange, Act: `role(empty)` is `role(empty, 1)`.
        let found = check_policy(
            "role empty { }\naccept policy { require: any(1) }\n\
             accept * { require: role(empty) }\n",
        );

        // Assert
        assert_eq!(
            found,
            [warning(
                "`role(empty)` asks for 1 reviewer of role `empty`, which has no member",
                "role(empty)"
            )]
        );
    }

    #[test]
    fn a_count_above_the_members_of_a_role_is_a_warning_at_the_predicate() {
        // Arrange, Act
        let found = check_rules("accept fiat * { require: role(chief, 2) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "`role(chief, 2)` asks for 2 reviewers of role `chief`, which has 1 member",
                "role(chief, 2)"
            )]
        );
    }

    #[test]
    fn owner_with_no_role_in_charge_of_a_tag_is_a_warning_at_the_predicate() {
        // Arrange, Act
        let found = check_policy(
            "role chief { dave }\nrelease * { require: role(chief) or owner(node) or owner(hold) }\n",
        );

        // Assert
        assert_eq!(
            found,
            [
                warning(
                    "`owner(node)` is never met: no role is in charge of a tag \
                     (`role <name> for #tag ...`)",
                    "owner(node)"
                ),
                warning(
                    "`owner(hold)` is never met: no role is in charge of a tag \
                     (`role <name> for #tag ...`)",
                    "owner(hold)"
                ),
            ]
        );
    }
}

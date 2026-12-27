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
use crate::graph::Side;
use crate::identity::Provider;
use crate::manifest::PhasesSection;
use crate::record::node::{Frontend, reviewer_name, same_name};
use crate::source::{Diagnostics, Error, Span, Spanned, Warning};

use super::ast::{
    Atom, Compare, DeclarationKind, Expr, Filter, Label, Member, Owner, Part, Pattern, Policy,
    Role, Rule, Selector, Target,
};
use super::select::PolicyPart;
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
///
/// `side_of` answers the side of the block with a full id, or `None` when
/// the argument leaves it on no single side: no objective reaches it, paths
/// leave it on both sides, or its id is defined more than once.
///
/// `single_points` (`inka check --single-points`) adds the warnings of
/// parts that hang on one person and of rules on nodes and holds that no
/// set of reviewers can meet (→ Whether the policy can still be changed).
#[must_use]
pub fn check<D>(
    policy: &Policy,
    blocks: &[Block<D>],
    side_of: &dyn Fn(&str) -> Option<Side>,
    phases: &PhasesSection,
    single_points: bool,
) -> Diagnostics {
    let mut checker = Checker {
        roles: HashMap::new(),
        blocks,
        side_of,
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
    checker.parts_no_one_could_replace(policy, single_points);
    if single_points {
        checker.requirements_no_one_could_meet(policy);
    }
    checker.found
}

/// What the rule a requirement is written in is on: what its predicates
/// may ask.
#[derive(Clone, Copy)]
struct On {
    label: Label,
    /// A rule on the parts of the policy.
    policy: bool,
    /// A rule on the policy that selects the part `current` and no other:
    /// `accept policy current`.
    current_alone: bool,
}

struct Checker<'a, D> {
    /// Each role by name, the first declaration of a name.
    roles: HashMap<&'a str, &'a Role>,
    blocks: &'a [Block<D>],
    /// The side of the block with a full id, when it is on one side only.
    side_of: &'a dyn Fn(&str) -> Option<Side>,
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

    /// The error of a member named by a name that no record can carry as
    /// its reviewer, by the rules a record holds its reviewer name to
    /// ([`reviewer_name`]): no record matches such a member, so it names no
    /// one.
    fn member(&mut self, member: &Member, span: Span) {
        match member {
            Member::Name(name) => {
                if let Err(reason) = reviewer_name(name) {
                    self.error(
                        span,
                        format!(
                            "no record can carry the name `{}` as its reviewer: {reason}",
                            print::member(member)
                        ),
                    );
                }
            }
            // An account is matched by the certificate of a signed record,
            // which names one of the providers an issuer signs for.
            Member::Account { provider, .. } => {
                if Provider::from_name(provider).is_none() {
                    self.error(
                        span,
                        format!(
                            "no certificate names an account of `{provider}`: the provider is \
                             `{}` or `{}`",
                            Provider::GitHub,
                            Provider::Google
                        ),
                    );
                }
            }
        }
    }

    fn declare(&mut self, role: &'a Role) {
        for tag in &role.tags {
            self.tag(tag);
        }
        for member in &role.members {
            self.member(&member.value, member.span);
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
            (Some(require), _) => {
                let on = On {
                    label,
                    policy: on_policy,
                    current_alone: matches!(rule.target.value, Target::Policy(Some(Part::Current))),
                };
                self.expr(&require.value, on);
            }
            (None, Label::Hold) => {}
            (None, _) => self.error(
                heading_span(rule),
                format!("{} needs `require:`", a_rule(label)),
            ),
        }
        if let Some(only) = &rule.only {
            for entry in &only.value {
                if on_policy && matches!(entry.value, Filter::Fresh(None)) {
                    self.error(
                        entry.span,
                        "a rule on the policy cannot filter by `fresh`: a record on a part is \
                         written in the phase of the version it accepts, which cannot be \
                         compared with the current phase of the version that is replaced; \
                         `fresh(p)` can be used"
                            .to_owned(),
                    );
                }
                self.filter(&entry.value, entry.span);
            }
        }
    }

    fn expr(&mut self, expr: &'a Expr, on: On) {
        let On {
            label,
            policy: on_policy,
            current_alone,
        } = on;
        let atom = match expr {
            Expr::Or(operands) | Expr::And(operands) => {
                for operand in operands {
                    self.expr(operand, on);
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
            // Asked of the part `current` and of nothing else: the rule
            // selects that part alone, so that what it asks is read from
            // its heading.
            Atom::EvalClean if !current_alone => {
                self.error(
                    span,
                    format!(
                        "only a rule on the part `current` of the policy (`accept policy \
                         current`) can ask for `{written}`: it asks that the evaluation passed \
                         when the acceptance of a new `current` was recorded"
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
            Atom::Including(member) => self.member(&member.value, member.span),
            Atom::Any(_) | Atom::Holder | Atom::Forbidden | Atom::EvalClean => {}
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

    /// Warns of a selector that selects no node. A tag no node carries, an
    /// id no node has and a namespace no node is under are reported at their
    /// place; the selector as a whole is reported only when each of its parts
    /// names something that exists, so that one typo is one warning.
    fn selector(&mut self, selector: &Selector) {
        let mut named_missing = false;
        for tag in &selector.tags {
            named_missing |= !self.tag(tag);
        }
        if !self.has_node(&selector.pattern.value) {
            let missing = match &selector.pattern.value {
                // With no node at all, the selector as a whole says so.
                Pattern::All => None,
                Pattern::Id(id) => Some(format!(
                    "the selector names `{id}`, and no node has that id"
                )),
                Pattern::Namespace(namespace) => Some(format!(
                    "the selector names the namespace `{namespace}`, and no node is under it"
                )),
            };
            if let Some(message) = missing {
                named_missing = true;
                self.warning(selector.pattern.span, message);
            }
        }
        // What the selector selects before `except` takes anything out.
        let rest = Selector {
            except: Vec::new(),
            ..selector.clone()
        };
        for entry in &selector.except {
            // `except *` takes out whatever the rest selects, and the
            // selector as a whole is then reported as matching no node.
            let (missing, unselected) = match &entry.value {
                Pattern::All => continue,
                Pattern::Id(id) => (
                    format!("`except` names `{id}`, and no node has that id"),
                    format!(
                        "`except` names `{id}`, which the rest of the selector `{}` does not \
                         select, so it takes out nothing",
                        print::selector(&rest)
                    ),
                ),
                Pattern::Namespace(namespace) => (
                    format!("`except` names the namespace `{namespace}`, and no node is under it"),
                    format!(
                        "`except` names the namespace `{namespace}`, and the rest of the \
                         selector `{}` selects no node under it, so it takes out nothing",
                        print::selector(&rest)
                    ),
                ),
            };
            if !self.has_node(&entry.value) {
                self.warning(entry.span, missing);
            } else if !named_missing
                && !self.blocks.iter().any(|block| {
                    select::selects(&rest, block)
                        && select::matches(&entry.value, &block.common().id.value)
                })
            {
                self.warning(entry.span, unselected);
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

    /// Errors of each `accept policy` rule that no set of reviewers can meet
    /// and that selects some part (→ Whether the policy can still be
    /// changed). A version is replaced under its own rules and roles, so once
    /// it were formal, no later version could change such a part.
    ///
    /// The rules that apply to a part are asked together, and since a
    /// requirement is monotone, the conjunction can be met exactly when each
    /// rule can: the error is on the rule, which names the parts it locks. A
    /// part with no rule applying needs `any(1)`, which anyone can give.
    ///
    /// With `single_points`, the same evaluation is made with each named
    /// member left out in turn, and a rule that could then not be met is a
    /// warning: the parts it selects hang on that one person.
    fn parts_no_one_could_replace(&mut self, policy: &'a Policy, single_points: bool) {
        let named = if single_points {
            named_members(policy)
        } else {
            Vec::new()
        };
        for declaration in &policy.declarations {
            let DeclarationKind::Rule(rule) = &declaration.kind else {
                continue;
            };
            let Target::Policy(part) = &rule.target.value else {
                continue;
            };
            if !self.applies_now(rule) {
                continue;
            }
            let Some(parts) = parts_selected(policy, part.as_ref()) else {
                continue;
            };
            let heading = canonical::heading(declaration);
            let reasons = self.never_met(rule, &Reading::default());
            if !reasons.is_empty() {
                self.error(
                    heading_span(rule),
                    format!(
                        "the rule `{heading}` can never be met, so no later version of the \
                         policy could change {parts}: {}",
                        reasons.join("; ")
                    ),
                );
                continue;
            }
            for member in &named {
                let without = Reading {
                    absent: Some(member),
                    ..Reading::default()
                };
                if !self.never_met(rule, &without).is_empty() {
                    self.warning(
                        heading_span(rule),
                        format!(
                            "the rule `{heading}` could not be met without `{}`, so a later \
                             version could change {parts} only with them",
                            print::member(member)
                        ),
                    );
                }
            }
        }
    }

    /// With `single_points`, warns of each rule on nodes or holds that no
    /// set of reviewers can meet at the `current` phase other than by
    /// `forbidden`, which says on purpose that a target cannot be accepted.
    ///
    /// The nodes a rule selects are those the counting applies it to: an
    /// `accept` rule those on the pro side, a `resolved` rule those on the
    /// con side. A `release` rule selects holds, which are placed on nodes
    /// of either side. A node on no single side — no objective reaches it,
    /// paths leave it on both sides, or its id is defined more than once —
    /// is reported as such by the checks of the graph, and is taken here as
    /// selected by neither an `accept` nor a `resolved` rule. A rule that
    /// selects no node applies to nothing, and is not read here.
    fn requirements_no_one_could_meet(&mut self, policy: &'a Policy) {
        for declaration in &policy.declarations {
            let DeclarationKind::Rule(rule) = &declaration.kind else {
                continue;
            };
            let Target::Nodes(selector) = &rule.target.value else {
                continue;
            };
            let side = match rule.label.value {
                Label::Accept => Some(Side::Pro),
                Label::Resolved => Some(Side::Con),
                Label::Release => None,
                Label::Hold => continue,
            };
            if !self.applies_now(rule) {
                continue;
            }
            let selected: Vec<&Block<D>> = self
                .blocks
                .iter()
                .filter(|block| {
                    select::selects(selector, block)
                        && side.is_none_or(|side| {
                            (self.side_of)(&block.common().id.value) == Some(side)
                        })
                })
                .collect();
            if selected.is_empty() {
                continue;
            }
            let node_tags: HashSet<&str> = selected
                .iter()
                .flat_map(|block| block.common().tags.iter().map(|tag| tag.value.as_str()))
                .collect();
            let reading = Reading {
                absent: None,
                forbidden_met: true,
                node_tags: Some(node_tags),
            };
            let reasons = self.never_met(rule, &reading);
            if !reasons.is_empty() {
                self.warning(
                    heading_span(rule),
                    format!(
                        "no set of reviewers can meet the rule `{}`: {}",
                        canonical::heading(declaration),
                        reasons.join("; ")
                    ),
                );
            }
        }
    }

    /// Whether the `when` of `rule` holds at the `current` phase. A phase
    /// that `phases` does not list is an error of its own, and the rule is
    /// read as applying so that the error is not hidden or repeated.
    fn applies_now(&self, rule: &Rule) -> bool {
        let Some(when) = &rule.when else {
            return true;
        };
        let index = self.phases.phase_index();
        let (Some(&current), Some(&named)) = (
            index.get(self.phases.current.as_str()),
            index.get(when.value.phase.value.as_str()),
        ) else {
            return true;
        };
        match when.value.compare {
            Compare::Less => current < named,
            Compare::LessEqual => current <= named,
            Compare::Equal => current == named,
            Compare::GreaterEqual => current >= named,
            Compare::Greater => current > named,
        }
    }

    /// Why no set of reviewers can meet `rule` at the `current` phase, or
    /// nothing when some set can: its filters admit no record, or its
    /// requirement, with each predicate replaced by whether it can be met at
    /// all, is false.
    fn never_met(&self, rule: &Rule, reading: &Reading<'_>) -> Vec<String> {
        let mut reasons = self.filters_admit_none(rule);
        if let Some(require) = &rule.require {
            reasons.extend(
                self.expr_never_met(&require.value, reading)
                    .unwrap_or_default(),
            );
        }
        reasons
    }

    /// Why the filters of `rule` admit no record. `signed`, `fresh`, and
    /// `fresh(p)` with `p` not later than `current` admit some, since a
    /// reviewer can still sign and record in the current phase. In a rule
    /// on the policy `fresh(p)` admits some for every phase of `phases`: a
    /// record on a part is written in the phase of the version it accepts,
    /// and a later version can advance `current` to `p`. A filter that
    /// names an unknown phase or front end is an error of its own and is
    /// not read here.
    fn filters_admit_none(&self, rule: &Rule) -> Vec<String> {
        let on_policy = matches!(rule.target.value, Target::Policy(_));
        let Some(only) = &rule.only else {
            return Vec::new();
        };
        let mut reasons = Vec::new();
        let index = self.phases.phase_index();
        let current = index.get(self.phases.current.as_str());
        let mut frontends: Option<Vec<&str>> = None;
        let mut frontend_filters = Vec::new();
        for entry in &only.value {
            match &entry.value {
                Filter::Fresh(None) if self.phases.is_empty() => reasons.push(
                    "`fresh` admits no record: the policy has no phases, so no record is in the \
                     current one"
                        .to_owned(),
                ),
                Filter::Fresh(Some(phase)) if !on_policy => {
                    if let (Some(current), Some(from)) = (current, index.get(phase.as_str()))
                        && from > current
                    {
                        reasons.push(format!(
                            "`fresh({phase})` admits no record before phase `{phase}`, and the \
                             policy is in `{}`",
                            self.phases.current
                        ));
                    }
                }
                Filter::Frontend(names)
                    if names
                        .iter()
                        .all(|name| FRONTENDS.iter().any(|known| known.name() == name)) =>
                {
                    frontend_filters.push(print::filter(&entry.value));
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    frontends = Some(match frontends {
                        None => names,
                        Some(kept) => kept
                            .into_iter()
                            .filter(|kept| names.contains(kept))
                            .collect(),
                    });
                }
                Filter::Fresh(_) | Filter::Signed | Filter::Frontend(_) => {}
            }
        }
        if frontends.is_some_and(|kept| kept.is_empty()) {
            reasons.push(format!(
                "its filters {} have no front end in common, so they admit no record",
                listing(&frontend_filters)
            ));
        }
        reasons
    }

    /// Why `expr` can never be met, or `None` when some set of reviewers
    /// meets it. There is no `not`, so the expression can be met exactly when
    /// it is true with each predicate replaced by whether it can be met at
    /// all: one evaluation, with no search over sets of reviewers.
    fn expr_never_met(&self, expr: &Expr, reading: &Reading<'_>) -> Option<Vec<String>> {
        match expr {
            Expr::And(operands) => {
                let reasons: Vec<String> = operands
                    .iter()
                    .filter_map(|operand| self.expr_never_met(operand, reading))
                    .flatten()
                    .collect();
                (!reasons.is_empty()).then_some(reasons)
            }
            Expr::Or(operands) => {
                let mut reasons = Vec::new();
                for operand in operands {
                    reasons.extend(self.expr_never_met(operand, reading)?);
                }
                Some(reasons)
            }
            Expr::Atom(atom) => self
                .atom_never_met(&atom.value, reading)
                .map(|reason| vec![reason]),
        }
    }

    /// Why the predicate `atom` can never be met under `reading`, or `None`
    /// when it can.
    ///
    /// `any(n)` and `holder` can always be met, since anyone may log in and
    /// record, and so can `including(a)` unless `a` is left out; `forbidden`
    /// never, unless the reading takes it as met. `eval-clean` can be met:
    /// the argument can be brought to pass the evaluation, so it leaves the
    /// part `current` changeable. `role(r, n)` can be met
    /// when the role can be held by `n` reviewers, told apart as the counting
    /// tells them apart: a member named by `id(...)` is one reviewer, and a
    /// member named by name is matched by any record with that name, signed
    /// by any account or unsigned, so it can be more than one. `owner(...)`
    /// is read only for rules on nodes and holds. A predicate that is an
    /// error or a warning where it is written (an unknown role, `owner(...)`
    /// on the policy or with no role in charge of a tag) is not read again
    /// here. Neither is a name no record can carry: it is an error where it
    /// is written, so it is read here as the name it was meant to be, and
    /// is never the member left out ([`named_members`]).
    fn atom_never_met(&self, atom: &Atom, reading: &Reading<'_>) -> Option<String> {
        let written = print::atom(atom);
        match atom {
            Atom::Forbidden if reading.forbidden_met => None,
            Atom::Forbidden => Some("`forbidden` is never met".to_owned()),
            Atom::Including(member) => reading
                .is_absent(&member.value)
                .then(|| format!("`{written}` asks for `{}`", print::member(&member.value))),
            Atom::Role { name, count } => {
                let role = self.roles.get(name.as_str())?;
                let wanted = usize::try_from(count.unwrap_or(1)).unwrap_or(usize::MAX);
                let present: Vec<&Member> = role
                    .members
                    .iter()
                    .map(|member| &member.value)
                    .filter(|member| !reading.is_absent(member))
                    .collect();
                if present
                    .iter()
                    .any(|member| matches!(member, Member::Name(_)))
                {
                    return None;
                }
                // Every member is named by `id(...)`, and one account listed
                // twice is one reviewer.
                let accounts: HashSet<String> =
                    present.iter().map(|member| print::member(member)).collect();
                match accounts.len() {
                    0 => Some(format!(
                        "`{written}` asks for role `{name}`, which has no member"
                    )),
                    held if held < wanted => Some(format!(
                        "`{written}` asks for {wanted} reviewers of role `{name}`, which can be \
                         held by {held} only: {}",
                        if held == 1 {
                            "its one member is named by `id(...)`"
                        } else {
                            "each of its members is named by `id(...)`"
                        }
                    )),
                    _ => None,
                }
            }
            Atom::Owner(owner) => {
                let node_tags = reading.node_tags.as_ref()?;
                if self.roles.values().all(|role| role.tags.is_empty()) {
                    return None;
                }
                let held = |in_charge: &dyn Fn(&Role) -> bool| {
                    self.roles
                        .values()
                        .any(|role| !role.members.is_empty() && in_charge(role))
                };
                let (met, what) = match owner {
                    Owner::Node => (
                        held(&|role| {
                            role.tags
                                .iter()
                                .any(|tag| node_tags.contains(tag.value.as_str()))
                        }),
                        "a tag of a node the rule selects",
                    ),
                    // A hold's tags are known only when it is recorded, so
                    // any tag may be among them.
                    Owner::Hold => (held(&|role| !role.tags.is_empty()), "a tag"),
                };
                (!met).then(|| {
                    format!(
                        "`{written}` asks for a member of a role in charge of {what}, and there \
                         is none"
                    )
                })
            }
            Atom::Any(_) | Atom::Holder | Atom::EvalClean => None,
        }
    }
}

/// How a requirement is read when `inka check` asks whether it can be met.
#[derive(Default)]
struct Reading<'m> {
    /// The member left out, when asking whether a rule hangs on them.
    absent: Option<&'m Member>,
    /// Whether `forbidden` is taken as met: a rule on nodes or holds that
    /// asks for it cannot be met on purpose, and is asked only whether
    /// something else stands in the way.
    forbidden_met: bool,
    /// The tags of the nodes a rule on nodes selects, which `owner(...)` is
    /// read against; `None` for a rule on the policy, which cannot ask for
    /// it.
    node_tags: Option<HashSet<&'m str>>,
}

impl Reading<'_> {
    /// Whether `member` is the member left out, told apart as the counting
    /// tells reviewers apart: names regardless of ASCII case.
    fn is_absent(&self, member: &Member) -> bool {
        self.absent
            .is_some_and(|absent| same_member(absent, member))
    }
}

/// Whether some record can carry `member` as its reviewer: an account can,
/// and a name can when a record accepts it as its reviewer name.
fn can_be_carried(member: &Member) -> bool {
    match member {
        Member::Name(name) => reviewer_name(name).is_ok(),
        Member::Account { provider, .. } => Provider::from_name(provider).is_some(),
    }
}

fn same_member(one: &Member, other: &Member) -> bool {
    match (one, other) {
        (Member::Name(one), Member::Name(other)) => same_name(one, other),
        (one @ Member::Account { .. }, other @ Member::Account { .. }) => one == other,
        _ => false,
    }
}

/// Every member `policy` names, once each and in the order of the file: the
/// members of its roles and the reviewers `including(...)` names. A name no
/// record can carry is left out: it is an error where it is written, and no
/// rule is said to hang on a name that names no one.
fn named_members(policy: &Policy) -> Vec<Member> {
    fn including(expr: &Expr, out: &mut Vec<Member>) {
        match expr {
            Expr::Or(operands) | Expr::And(operands) => {
                for operand in operands {
                    including(operand, out);
                }
            }
            Expr::Atom(atom) => {
                if let Atom::Including(member) = &atom.value {
                    out.push(member.value.clone());
                }
            }
        }
    }
    let mut all = Vec::new();
    for declaration in &policy.declarations {
        match &declaration.kind {
            DeclarationKind::Role(role) => {
                all.extend(role.members.iter().map(|member| member.value.clone()));
            }
            DeclarationKind::Rule(rule) => {
                if let Some(require) = &rule.require {
                    including(&require.value, &mut all);
                }
            }
            DeclarationKind::Phases(_) | DeclarationKind::Current(_) => {}
        }
    }
    let mut named: Vec<Member> = Vec::new();
    for member in all {
        if can_be_carried(&member) && !named.iter().any(|known| same_member(known, &member)) {
            named.push(member);
        }
    }
    named
}

/// The parts of `policy` that `part` selects, said as a message names
/// them, or `None` when it selects none. A rule with no part names every
/// part, so it is said as such.
fn parts_selected(policy: &Policy, part: Option<&Part>) -> Option<String> {
    if part.is_none() {
        return Some("any part of the policy".to_owned());
    }
    let mut named: Vec<String> = policy
        .declarations
        .iter()
        .filter(|declaration| select::selects_part(part, PolicyPart::Declaration(declaration)))
        .map(|declaration| match &declaration.kind {
            DeclarationKind::Role(role) => format!("role `{}`", role.name.value),
            DeclarationKind::Phases(_) => "`phases`".to_owned(),
            DeclarationKind::Current(_) => "`current`".to_owned(),
            DeclarationKind::Rule(_) => format!("the rule `{}`", canonical::heading(declaration)),
        })
        .collect();
    if select::selects_part(part, PolicyPart::List) {
        named.push("the list of declarations".to_owned());
    }
    match named.as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        [rest @ .., last] => Some(format!("{} or {last}", rest.join(", "))),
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

    use crate::graph::Graph;
    use crate::interpolate::{RenderedDescription, interpolate};
    use crate::lexer::Lexer;
    use crate::parser::parse as parse_argument;
    use crate::policy::{parse, phases};
    use crate::source::SourceMap;

    /// A node of every mode, tagged `#power` or `#thermal`; `bus` is put
    /// under the namespace `power`. `doubt`, tagged `#risk`, is the one node on
    /// the con side.
    const ARGUMENT: &str = "\
objective root #power {
  ```
  r
  ```
  supporters: power::bus, heritage
  defeaters: doubt
}

fiat doubt #risk {
  ```
  d
  ```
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
        check_policy_with(policy, false)
    }

    /// Checks `policy` against `ARGUMENT`, with `--single-points` when
    /// `single_points`.
    fn check_policy_with(policy: &str, single_points: bool) -> Vec<Finding> {
        check_policy_where(policy, single_points, &[])
    }

    /// As [`check_policy_with`], with the nodes named in `unsided` on no
    /// single side, as a node on both sides or on none is.
    fn check_policy_where(policy: &str, single_points: bool, unsided: &[&str]) -> Vec<Finding> {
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
        // The sides are those `graph::check` gives the check.
        let values = HashMap::new();
        let blocks: Vec<Block<RenderedDescription>> = parsed
            .blocks
            .into_iter()
            .map(|block| {
                let rendered =
                    interpolate(&block.common().description, &values).expect("interpolates");
                block.with_description(rendered)
            })
            .collect();
        let usable = Graph::build_usable(&blocks);
        assert!(usable.errors().is_empty(), "{:?}", usable.errors());
        let policy_id = map.add_file("p.inkapolicy".into(), policy.to_owned());
        let parse = parse(policy_id, policy);
        assert!(parse.errors.is_empty(), "{:?}", parse.errors);
        let phases = phases(&parse.policy).expect("the phases are declared well");

        let found = check(
            &parse.policy,
            &blocks,
            &|id| (!unsided.contains(&id)).then(|| usable.side(id)).flatten(),
            &phases,
            single_points,
        );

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

    /// Checks `PREAMBLE` and `rules` with `--single-points`; the preamble's
    /// chief, `dave`, is alone, so the warning on the rule on the policy is
    /// left out.
    fn check_rules_with(rules: &str) -> Vec<Finding> {
        check_policy_with(&format!("{PREAMBLE}{rules}"), true)
            .into_iter()
            .filter(|found| found.at != "accept policy")
            .collect()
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
    fn eval_clean_is_asked_by_a_rule_on_the_part_current_alone() {
        // Arrange, Act: the rule on `current`, with and without `or`; then
        // each rule that cannot ask it — on nodes, on holds, on every part
        // of the policy, and on another part.
        let asked = check_rules(
            "accept policy current { require: eval-clean and (role(chief) or any(2)) }\n",
        );
        let elsewhere = check_rules(
            "accept fiat * { require: eval-clean }\n\
             resolved * { require: any(1) or eval-clean }\n\
             release * { require: holder and eval-clean }\n\
             accept policy phases { require: eval-clean }\n\
             accept policy rule { require: role(chief) and eval-clean }\n",
        );
        let every_part = check_policy(
            "role chief { dave }\naccept * { require: role(chief) }\n\
             accept policy { require: eval-clean and role(chief) }\n",
        );

        // Assert: an error at the predicate, wherever it stands in the
        // requirement.
        let refused = || {
            error(
                "only a rule on the part `current` of the policy (`accept policy current`) can \
                 ask for `eval-clean`: it asks that the evaluation passed when the acceptance \
                 of a new `current` was recorded",
                "eval-clean",
            )
        };
        assert_eq!(asked, []);
        assert_eq!(
            elsewhere,
            [refused(), refused(), refused(), refused(), refused()]
        );
        assert_eq!(every_part, [refused()]);
    }

    #[test]
    fn eval_clean_can_be_met_so_it_locks_no_part_and_hangs_on_no_one() {
        // Arrange: the chief is alone, and the rule on `current` asks for
        // a clean evaluation beside them, or for one alone.
        let with_the_chief = "role chief { dave }\naccept * { require: role(chief) }\n\
             phases { draft, pdr }\ncurrent draft\n\
             accept policy current { require: eval-clean and role(chief) }\n";
        let alone = with_the_chief.replace("eval-clean and role(chief)", "eval-clean");

        // Act
        let plain = check_policy(with_the_chief);
        let single_points = check_policy_with(with_the_chief, true);
        let alone = check_policy_with(&alone, true);

        // Assert: `eval-clean` is read as one that can be met, so the part
        // is not one no later version could change; with the option the
        // rule hangs on the chief for `role(chief)`, and on no one for
        // `eval-clean`.
        assert_eq!(plain, []);
        assert_eq!(
            single_points,
            [hangs("accept policy current", "dave", "`current`")]
        );
        assert_eq!(alone, []);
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
    fn an_account_of_a_provider_no_certificate_names_is_an_error_at_the_member() {
        // Arrange, Act: in a role, and in `including(...)`.
        let found = check_policy(
            "role chief { dave, id(gitlab:7) }\n\
             accept policy { require: role(chief) or including(id(gitlab:7)) }\n",
        );

        // Assert
        let unknown = || {
            error(
                "no certificate names an account of `gitlab`: the provider is `github` or `google`",
                "id(gitlab:7)",
            )
        };
        assert_eq!(found, [unknown(), unknown()]);
    }

    /// The error of a member named by `name`, as written, for `reason`.
    fn no_record_carries(name: &str, reason: &str) -> Finding {
        error(
            &format!("no record can carry the name `{name}` as its reviewer: {reason}"),
            name,
        )
    }

    #[test]
    fn a_member_of_a_role_no_record_can_carry_is_an_error_at_the_name() {
        // Arrange, Act: a record refuses a reviewer name with a space, and
        // one that is a device on Windows, quoted or not.
        let found = check_policy(
            "\
role chief { dave, \"Alice Smith\", con }
accept * { require: role(chief) }
accept policy { require: role(chief) }
",
        );

        // Assert: in the words of the record's own refusal.
        assert_eq!(
            found,
            [
                no_record_carries(
                    "\"Alice Smith\"",
                    "it contains ` `; a name is ASCII letters and digits and `.`, `_`, `-`, `+`, \
                     `@`"
                ),
                no_record_carries(
                    "con",
                    "it is the name of a device on Windows, with or without what follows the \
                     first `.`"
                ),
            ]
        );
    }

    #[test]
    fn a_name_in_including_no_record_can_carry_is_an_error_at_the_name() {
        // Arrange, Act
        let found = check_policy(
            "accept * { require: any(1) or including(\"Alice Smith\") }\n\
             accept policy { require: including(id(github:1)) }\n",
        );

        // Assert: `id(...)` is no name.
        assert_eq!(
            found,
            [no_record_carries(
                "\"Alice Smith\"",
                "it contains ` `; a name is ASCII letters and digits and `.`, `_`, `-`, `+`, `@`"
            )]
        );
    }

    #[test]
    fn a_quoted_name_a_record_can_carry_is_no_error() {
        // Arrange, Act
        let found = check_policy_with(
            "\
role chief { \"alice@example.com\", \"bob+inka@example.com\" }
accept * { require: role(chief) }
accept policy { require: role(chief) or including(\"carol@example.com\") }
",
            true,
        );

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn a_name_no_record_can_carry_is_one_finding_and_no_rule_hangs_on_it() {
        // Arrange
        let space =
            "it contains ` `; a name is ASCII letters and digits and `.`, `_`, `-`, `+`, `@`";
        let in_role = "role chief { \"Alice Smith\" }\naccept * { require: role(chief) }\n\
                       accept policy { require: role(chief) }\n";
        let in_including = "accept policy { require: including(\"Alice Smith\") }\n";

        // Act
        let found = [in_role, in_including]
            .map(|policy| (check_policy(policy), check_policy_with(policy, true)));

        // Assert: neither the lock check nor `--single-points` says more of
        // the rule that reads the name.
        for (without, with) in found {
            assert_eq!(without, [no_record_carries("\"Alice Smith\"", space)]);
            assert_eq!(with, [no_record_carries("\"Alice Smith\"", space)]);
        }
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

    // ------------------------------------- parts no one could replace

    /// The message of a rule on the policy that can never be met.
    fn locks(heading: &str, parts: &str, reasons: &str) -> Finding {
        error(
            &format!(
                "the rule `{heading}` can never be met, so no later version of the policy could \
                 change {parts}: {reasons}"
            ),
            heading,
        )
    }

    #[test]
    fn a_part_needing_two_of_a_role_with_one_account_is_an_error_at_the_rule() {
        // Arrange, Act: the one chief is named by `id(...)`, so is one reviewer.
        let found = check_policy(
            "role chief { id(github:1) }\naccept policy { require: role(chief, 2) }\n",
        );

        // Assert: the warning on the count stands beside the error.
        assert_eq!(
            found,
            [
                locks(
                    "accept policy",
                    "any part of the policy",
                    "`role(chief, 2)` asks for 2 reviewers of role `chief`, which can be held by \
                     1 only: its one member is named by `id(...)`"
                ),
                warning(
                    "`role(chief, 2)` asks for 2 reviewers of role `chief`, which has 1 member",
                    "role(chief, 2)"
                ),
            ]
        );
    }

    #[test]
    fn a_member_named_by_name_can_be_more_than_one_reviewer() {
        // Arrange, Act: a name is matched by any record with that name, signed
        // by any account or unsigned, even under `only: signed`.
        let found = check_policy(
            "role chief { dave }\naccept policy { require: role(chief, 2) only: signed }\n",
        );

        // Assert: the member count is no upper bound; only the warning stays.
        assert_eq!(
            found,
            [warning(
                "`role(chief, 2)` asks for 2 reviewers of role `chief`, which has 1 member",
                "role(chief, 2)"
            )]
        );
    }

    #[test]
    fn members_named_by_id_count_one_each_and_one_account_listed_twice_once() {
        // Arrange, Act
        let met = check_policy(
            "role chief { id(github:1), id(github:2) }\naccept policy { require: role(chief, 2) }\n",
        );
        let unmet = check_policy(
            "role chief { id(github:1), id(github:2), id(github:2) }\n\
             accept policy { require: role(chief, 3) }\n",
        );

        // Assert
        assert_eq!(met, []);
        assert_eq!(
            unmet,
            [
                locks(
                    "accept policy",
                    "any part of the policy",
                    "`role(chief, 3)` asks for 3 reviewers of role `chief`, which can be held by \
                     2 only: each of its members is named by `id(...)`"
                ),
                warning(
                    "`role(chief, 3)` asks for 3 reviewers of role `chief`, which has 2 members",
                    "role(chief, 3)"
                ),
            ]
        );
    }

    #[test]
    fn a_part_needing_an_empty_role_is_an_error_that_names_the_part() {
        // Arrange, Act
        let found =
            check_rules("role board { }\naccept policy role board { require: role(board) }\n");

        // Assert
        assert_eq!(
            found,
            [
                locks(
                    "accept policy role board",
                    "role `board`",
                    "`role(board)` asks for role `board`, which has no member"
                ),
                warning(
                    "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                    "role(board)"
                )
            ]
        );
    }

    #[test]
    fn forbidden_on_a_part_is_an_error_unless_another_operand_of_or_can_be_met() {
        // Arrange, Act
        let forbidden =
            check_rules("accept policy current { require: role(chief) and forbidden }\n");
        let or = check_rules("accept policy current { require: forbidden or any(1) }\n");

        // Assert: the reason is the operand that cannot be met.
        assert_eq!(
            forbidden,
            [locks(
                "accept policy current",
                "`current`",
                "`forbidden` is never met"
            )]
        );
        assert_eq!(or, []);
    }

    #[test]
    fn a_disjunction_no_operand_of_which_can_be_met_gives_every_reason() {
        // Arrange, Act
        let found = check_rules(
            "role board { }\naccept policy phases { require: forbidden or role(board) }\n",
        );

        // Assert
        assert_eq!(
            found,
            [
                locks(
                    "accept policy phases",
                    "`phases`",
                    "`forbidden` is never met; `role(board)` asks for role `board`, which has \
                     no member"
                ),
                warning(
                    "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                    "role(board)"
                )
            ]
        );
    }

    #[test]
    fn front_end_filters_with_none_in_common_admit_no_record() {
        // Arrange, Act
        let none = check_rules(
            "accept policy list { require: any(1) only: frontend(browser), frontend(review) }\n",
        );
        let some = check_rules(
            "accept policy list { require: any(1) only: frontend(browser, review), frontend(review) }\n",
        );

        // Assert
        assert_eq!(
            none,
            [locks(
                "accept policy list",
                "the list of declarations",
                "its filters `frontend(browser)`, `frontend(review)` have no front end in \
                 common, so they admit no record"
            )]
        );
        assert_eq!(some, []);
    }

    #[test]
    fn fresh_of_a_phase_after_current_admits_no_record_in_a_rule_on_nodes_only() {
        // Arrange, Act: the policy is in `pdr`. A record on a part is
        // written in the phase of the version it accepts, so a later
        // version that advances `current` to `cdr` meets the rule on the
        // policy (`tests/policy_formal.rs`); no record on a node is in
        // `cdr` yet.
        let on_the_policy =
            check_rules("accept policy current { require: any(1) only: fresh(cdr) }\n");
        let on_another_part =
            check_rules("accept policy role chief { require: any(1) only: fresh(cdr) }\n");
        let reached = check_rules(
            "accept policy current { require: any(1) only: fresh(draft), fresh(pdr), signed }\n",
        );
        let on_nodes = check_rules_with("accept fiat * { require: any(1) only: fresh(cdr) }\n");

        // Assert
        assert_eq!(on_the_policy, []);
        assert_eq!(on_another_part, []);
        assert_eq!(reached, []);
        assert_eq!(
            on_nodes,
            [unmeetable(
                "accept fiat *",
                "`fresh(cdr)` admits no record before phase `cdr`, and the policy is in `pdr`"
            )]
        );
    }

    #[test]
    fn a_bare_fresh_in_a_rule_on_the_policy_is_an_error_and_fresh_of_a_phase_is_not() {
        // Arrange, Act
        let bare = check_rules("accept policy current { require: any(1) only: fresh, signed }\n");
        let of_a_phase =
            check_rules("accept policy current { require: any(1) only: fresh(pdr) }\n");
        let on_nodes = check_rules("accept fiat * #power { require: any(1) only: fresh }\n");

        // Assert: the error is at the filter, and says what to write.
        assert_eq!(
            bare,
            [error(
                "a rule on the policy cannot filter by `fresh`: a record on a part is written \
                 in the phase of the version it accepts, which cannot be compared with the \
                 current phase of the version that is replaced; `fresh(p)` can be used",
                "fresh"
            )]
        );
        assert_eq!(of_a_phase, []);
        assert_eq!(on_nodes, []);
    }

    #[test]
    fn fresh_in_a_policy_without_phases_admits_no_record() {
        // Arrange, Act
        let found = check_policy("accept policy { require: any(1) only: fresh }\n");

        // Assert: beside the error every bare `fresh` in a rule on the
        // policy is.
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            found[1..],
            [locks(
                "accept policy",
                "any part of the policy",
                "`fresh` admits no record: the policy has no phases, so no record is in the \
                 current one"
            )]
        );
    }

    #[test]
    fn a_rule_whose_when_does_not_hold_at_current_does_not_apply() {
        // Arrange, Act: `when` on the policy is an error of its own; the
        // check reads the rule at `current`, `pdr`.
        let later = check_rules("accept policy current when phase >= cdr { require: forbidden }\n");
        let now = check_rules("accept policy current when phase <= pdr { require: forbidden }\n");

        // Assert
        let when_error = |at: &str| {
            error(
                "a rule on the policy cannot have `when`: it applies to every version",
                at,
            )
        };
        assert_eq!(later, [when_error("when phase >= cdr")]);
        assert_eq!(
            now,
            [
                when_error("when phase <= pdr"),
                locks(
                    "accept policy current when phase <= pdr",
                    "`current`",
                    "`forbidden` is never met"
                ),
            ]
        );
    }

    #[test]
    fn a_part_no_rule_applies_to_needs_any_one_and_a_rule_on_no_part_locks_nothing() {
        // Arrange, Act: only role `chief` is ruled; `rule #thermal` selects
        // no rule.
        let found = check_policy(
            "\
role chief { dave }
phases { draft, pdr }
current pdr
accept * { require: role(chief) }
accept policy role chief { require: forbidden }
accept policy rule #power { require: forbidden }
",
        );

        // Assert: one error, on role `chief` alone.
        assert_eq!(
            found,
            [
                locks(
                    "accept policy role chief",
                    "role `chief`",
                    "`forbidden` is never met"
                ),
                warning(
                    "no rule's selector names the tag `#power`, so `policy rule` selects no rule \
                     by it",
                    "policy rule #power"
                ),
            ]
        );
    }

    #[test]
    fn a_rule_on_rules_names_each_rule_it_selects() {
        // Arrange, Act: `rule` alone selects every rule, those on the policy
        // too; `rule #power` the rules on nodes whose selector names it.
        let found = check_policy(
            "\
role chief { dave }
accept * #power { require: role(chief) }
accept fiat * { require: any(1) }
accept policy rule #power { require: forbidden }
accept policy rule { require: forbidden }
",
        );

        // Assert
        assert_eq!(
            found,
            [
                locks(
                    "accept policy rule #power",
                    "the rule `accept * #power`",
                    "`forbidden` is never met"
                ),
                locks(
                    "accept policy rule",
                    "the rule `accept * #power`, the rule `accept fiat *`, the rule `accept \
                     policy rule #power` or the rule `accept policy rule`",
                    "`forbidden` is never met"
                ),
            ]
        );
    }

    #[test]
    fn a_rule_on_nodes_that_no_one_can_meet_is_no_error() {
        // Arrange, Act: whether the argument can be accepted is not what this
        // check decides.
        let found = check_rules("accept fiat * { require: forbidden }\n");

        // Assert
        assert_eq!(found, []);
    }

    // ------------------------------------------- with --single-points

    /// The warning of a rule on the policy that hangs on `member`.
    fn hangs(heading: &str, member: &str, parts: &str) -> Finding {
        warning(
            &format!(
                "the rule `{heading}` could not be met without `{member}`, so a later version \
                 could change {parts} only with them"
            ),
            heading,
        )
    }

    /// The warning of a rule on nodes or holds no set of reviewers can meet.
    fn unmeetable(heading: &str, reasons: &str) -> Finding {
        warning(
            &format!("no set of reviewers can meet the rule `{heading}`: {reasons}"),
            heading,
        )
    }

    #[test]
    fn a_part_that_hangs_on_one_person_is_warned_of_with_the_option_only() {
        // Arrange
        let policy = "role chief { dave }\naccept * { require: role(chief) }\n\
                      accept policy { require: role(chief) }\n";

        // Act
        let without = check_policy(policy);
        let with = check_policy_with(policy, true);

        // Assert
        assert_eq!(without, []);
        assert_eq!(
            with,
            [hangs("accept policy", "dave", "any part of the policy")]
        );
    }

    #[test]
    fn a_part_two_people_can_each_accept_hangs_on_neither() {
        // Arrange, Act
        let found = check_policy_with(
            "role chief { dave, erin }\naccept * { require: role(chief) }\n\
             accept policy { require: role(chief) }\n",
            true,
        );

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn a_role_without_its_name_member_falls_back_to_its_accounts() {
        // Arrange, Act: without `dave`, one account is left, which is one
        // reviewer; without the account, `dave` can still be more than one.
        let found = check_policy_with(
            "role chief { dave, id(github:1) }\nphases { draft }\ncurrent draft\n\
             accept * { require: role(chief) }\naccept policy current { require: role(chief, 2) }\n",
            true,
        );

        // Assert
        assert_eq!(found, [hangs("accept policy current", "dave", "`current`")]);
    }

    #[test]
    fn a_name_in_including_is_left_out_in_turn_too() {
        // Arrange, Act: `phases` needs erin; `current` needs erin or a chief.
        let found = check_policy_with(
            "\
role chief { dave, Erin }
phases { draft }
current draft
accept * { require: role(chief) }
accept policy phases { require: including(erin) }
accept policy current { require: including(erin) or role(chief) }
",
            true,
        );

        // Assert: `Erin` and `erin` are one person, told apart as the counting
        // tells names apart.
        assert_eq!(found, [hangs("accept policy phases", "Erin", "`phases`")]);
    }

    #[test]
    fn a_rule_that_is_an_error_is_not_warned_of_again() {
        // Arrange, Act
        let found = check_policy_with(
            "role chief { dave }\naccept * { require: role(chief) }\n\
             accept policy { require: role(chief) and forbidden }\n",
            true,
        );

        // Assert
        assert_eq!(
            found,
            [locks(
                "accept policy",
                "any part of the policy",
                "`forbidden` is never met"
            )]
        );
    }

    #[test]
    fn a_rule_on_nodes_no_set_of_reviewers_can_meet_is_warned_of_with_the_option_only() {
        // Arrange
        let policy = "role board { }\naccept fiat * { require: role(board) }\n";

        // Act
        let without = check_policy(policy);
        let with = check_policy_with(policy, true);

        // Assert
        // The count warning is there either way; the option adds the rule.
        assert_eq!(
            without,
            [warning(
                "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                "role(board)"
            )]
        );
        assert_eq!(
            with,
            [
                warning(
                    "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                    "role(board)"
                ),
                unmeetable(
                    "accept fiat *",
                    "`role(board)` asks for role `board`, which has no member"
                ),
            ]
        );
    }

    #[test]
    fn forbidden_on_a_rule_on_nodes_is_meant_and_not_warned_of() {
        // Arrange, Act
        let found = check_policy_with(
            "\
role board { }
accept fiat * { require: forbidden }
resolved * { require: forbidden and role(board) }
",
            true,
        );

        // Assert: only what stands in the way besides `forbidden`.
        assert_eq!(
            found,
            [
                warning(
                    "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                    "role(board)"
                ),
                unmeetable(
                    "resolved *",
                    "`role(board)` asks for role `board`, which has no member"
                ),
            ]
        );
    }

    #[test]
    fn the_filters_of_a_rule_on_nodes_are_read_at_current() {
        // Arrange, Act
        let found = check_rules_with(
            "\
accept fiat * { require: any(1) only: fresh(cdr) }
accept bind * when phase >= cdr { require: any(1) only: fresh(cdr) }
",
        );

        // Assert: the second rule does not apply in `pdr`.
        assert_eq!(
            found,
            [unmeetable(
                "accept fiat *",
                "`fresh(cdr)` admits no record before phase `cdr`, and the policy is in `pdr`"
            )]
        );
    }

    #[test]
    fn owner_node_needs_a_member_of_a_role_in_charge_of_a_tag_of_a_selected_node() {
        // Arrange, Act: `power-lead` is in charge of `#power` and has members;
        // `thermal-lead` is in charge of `#thermal` and has none.
        let found = check_policy_with(
            "\
role power-lead for #power { alice }
role thermal-lead for #thermal { }
accept * #power { require: owner(node) }
accept structure * { require: owner(node) }
",
            true,
        );

        // Assert
        assert_eq!(
            found,
            [unmeetable(
                "accept structure *",
                "`owner(node)` asks for a member of a role in charge of a tag of a node the rule \
                 selects, and there is none"
            )]
        );
    }

    #[test]
    fn owner_hold_needs_a_member_of_any_role_in_charge_of_a_tag() {
        // Arrange, Act: a hold's tags are known only when it is recorded.
        let with_member = check_policy_with(
            "role power-lead for #power { alice }\nrelease * { require: owner(hold) }\n",
            true,
        );
        let without = check_policy_with(
            "role power-lead for #power { }\nrelease * { require: owner(hold) }\n",
            true,
        );

        // Assert
        assert_eq!(with_member, []);
        assert_eq!(
            without,
            [unmeetable(
                "release *",
                "`owner(hold)` asks for a member of a role in charge of a tag, and there is none"
            )]
        );
    }

    #[test]
    fn a_rule_on_nodes_is_read_for_the_nodes_of_its_side_only() {
        // Arrange, Act: `doubt`, a fiat node, is the one node on the con
        // side, so `resolved bind *` and `accept doubt` apply to no node.
        let found = check_policy_with(
            "\
role board { }
resolved bind * { require: role(board) }
accept doubt { require: role(board) }
resolved fiat * { require: role(board) }
",
            true,
        );

        // Assert: the count is warned of where it is written; only the rule
        // that applies to a node is read.
        let count = || {
            warning(
                "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                "role(board)",
            )
        };
        assert_eq!(
            found,
            [
                count(),
                count(),
                count(),
                unmeetable(
                    "resolved fiat *",
                    "`role(board)` asks for role `board`, which has no member"
                ),
            ]
        );
    }

    #[test]
    fn a_node_on_no_single_side_is_selected_by_no_accept_or_resolved_rule_and_still_by_a_release() {
        // Arrange, Act: each rule selects `doubt` alone, which has no side
        // here, and asks for a role no one holds.
        let found = check_policy_where(
            "\
role board { }
accept doubt { require: role(board) }
resolved doubt { require: role(board) }
release doubt { require: role(board) }
",
            true,
            &["doubt"],
        );

        // Assert: the count is warned of where it is written; of the rules,
        // only the release, which selects holds and not nodes of a side, is
        // read.
        let count = || {
            warning(
                "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                "role(board)",
            )
        };
        assert_eq!(
            found,
            [
                count(),
                count(),
                count(),
                unmeetable(
                    "release doubt",
                    "`role(board)` asks for role `board`, which has no member"
                ),
            ]
        );
    }

    #[test]
    fn owner_node_reads_the_tags_of_the_nodes_of_the_side_of_the_rule() {
        // Arrange, Act: of the fiat nodes, `power::bus` on the pro side
        // carries `#power` and `doubt` on the con side `#risk`; `risk-lead`
        // has no member.
        let found = check_policy_with(
            "\
role power-lead for #power { alice }
role risk-lead for #risk { }
accept fiat * { require: owner(node) }
resolved fiat * { require: owner(node) }
",
            true,
        );

        // Assert: the tag of `power::bus` does not answer for `doubt`.
        assert_eq!(
            found,
            [unmeetable(
                "resolved fiat *",
                "`owner(node)` asks for a member of a role in charge of a tag of a node the rule \
                 selects, and there is none"
            )]
        );
    }

    #[test]
    fn a_rule_on_nodes_that_selects_no_node_is_not_read() {
        // Arrange, Act
        let found = check_policy_with(
            "role board { }\naccept * #safety { require: role(board) }\n",
            true,
        );

        // Assert: the tag is warned of; the requirement is not.
        assert_eq!(
            found,
            [
                warning("no node carries the tag `#safety`", "#safety"),
                warning(
                    "`role(board)` asks for 1 reviewer of role `board`, which has no member",
                    "role(board)"
                )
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
    fn a_namespace_with_a_node_under_it_is_no_finding() {
        // Arrange, Act: `bus` is `power::bus`, a fiat on the pro side.
        let found = check_rules(
            "accept power::* { require: any(1) }\n\
             accept * except power::* { require: any(1) }\n",
        );

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn a_namespace_no_node_is_under_is_a_warning_at_the_pattern() {
        // Arrange, Act: `root` is a node, and no namespace; `powerful` only
        // starts as `power` does. The selector as a whole is not reported
        // again.
        let found = check_rules(
            "accept root::* { require: any(1) }\n\
             release fiat powerful::* #power { require: holder }\n",
        );

        // Assert
        assert_eq!(
            found,
            [
                warning(
                    "the selector names the namespace `root`, and no node is under it",
                    "root::*"
                ),
                warning(
                    "the selector names the namespace `powerful`, and no node is under it",
                    "powerful::*"
                ),
            ]
        );
    }

    #[test]
    fn a_namespace_whose_nodes_the_mode_or_tags_leave_out_is_a_warning_at_the_selector() {
        // Arrange, Act: `power::bus` is the one node under `power`, a fiat.
        let found = check_rules("accept structure power::* { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "the selector `structure power::*` matches no node",
                "structure power::*"
            )]
        );
    }

    #[test]
    fn an_except_namespace_no_node_is_under_is_a_warning_at_the_pattern() {
        // Arrange, Act
        let found =
            check_rules("accept * except power::heritage::*, power::* { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "`except` names the namespace `power::heritage`, and no node is under it",
                "power::heritage::*"
            )]
        );
    }

    #[test]
    fn an_except_namespace_the_rest_of_the_selector_does_not_select_is_a_warning() {
        // Arrange, Act: `power::bus` is under `power`, and carries no
        // `#thermal`.
        let found = check_rules("accept * #thermal except power::* { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "`except` names the namespace `power`, and the rest of the selector \
                 `* #thermal` selects no node under it, so it takes out nothing",
                "power::*"
            )]
        );
    }

    #[test]
    fn an_except_namespace_that_takes_out_every_node_is_a_warning_at_the_selector() {
        // Arrange, Act
        let found = check_rules("accept power::* except power::* { require: any(1) }\n");

        // Assert
        assert_eq!(
            found,
            [warning(
                "the selector `power::* except power::*` matches no node",
                "power::* except power::*"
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

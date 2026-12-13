//! What the rules of a policy ask of the acceptances of a node
//! (`docs/en/design/policy-language.md` → Rules, Requirements, Filters, How
//! rules combine).
//!
//! The counting rule ([`crate::counting`]) decides which acceptances count
//! for a node: those whose kind and view hash are the node's, whose label
//! fits its side, and that are their reviewers' last judgements. That is the
//! same with a policy and without one. What a policy replaces is the test
//! made of them afterwards: instead of one acceptance from anyone, every
//! `accept` rule (on the pro side) or `resolved` rule (on the con side) that
//! selects the node and whose `when` holds must be met. No rule overrides
//! another, and with none applying the built-in `any(1)` is asked.
//!
//! A rule is met when its requirement holds of the set of reviewers of the
//! acceptances its filters keep. The acceptances come one per reviewer, as
//! the counting tells reviewers apart, so one reviewer is one member of the
//! set, and may satisfy several predicates of it.
//!
//! Holds, the expiry of `until:` and evidence are not read here: they stay
//! as the counting and the evaluation decide them.

use std::collections::HashMap;

use crate::eval::{EvalError, PhaseOrder};
use crate::graph::Side;
use crate::record::v2::{Record, same_name};
use crate::view::ViewNode;

use super::ast::{
    Atom, Compare, Declaration, DeclarationKind, Entry, Expr, Filter, Label, Member, Owner, Policy,
    Role, Rule, Selector, Target,
};
use super::{canonical, select};

/// The rules of a policy that ask for acceptances of nodes, as they apply
/// in the current phase.
#[derive(Debug)]
pub(crate) struct NodeRules<'a> {
    /// The `accept` and `resolved` rules on nodes whose `when` holds in the
    /// current phase, in the order of the file.
    rules: Vec<NodeRule<'a>>,
    /// Each role by name: the first declaration of a name, as `inka check`
    /// reads a name declared twice.
    roles: HashMap<&'a str, &'a Role>,
    phases: &'a PhaseOrder,
}

/// One rule on nodes, with the heading blame names it by.
#[derive(Debug)]
struct NodeRule<'a> {
    rule: &'a Rule,
    selector: &'a Selector,
    /// The side whose nodes the rule applies to: `accept` the pro side,
    /// `resolved` the con side.
    side: Side,
    /// The heading in canonical form, by which a rule is told apart.
    heading: String,
}

/// What the rules that apply to a node say of its acceptances.
#[derive(Debug)]
pub(crate) struct Verdict<'r> {
    /// Whether any rule applies to the node. When none does, the built-in
    /// `any(1)` is asked instead, and the rest of the verdict says nothing.
    pub applies: bool,
    /// The headings of the rules that apply and are not met, in the order of
    /// the file.
    pub unmet: Vec<String>,
    /// The acceptances the filters of every rule that applies keep: those
    /// that count under each of them.
    pub kept: Vec<&'r Record>,
}

impl<'a> NodeRules<'a> {
    /// The rules of `policy` on nodes, in the current phase of `phases`.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::UnknownPolicyPhase`] when a `when` or a
    /// `fresh(p)` of such a rule names a phase the declared order does not
    /// list: it cannot be compared, and `inka check` reports it.
    pub(crate) fn new(policy: &'a Policy, phases: &'a PhaseOrder) -> Result<Self, EvalError> {
        let mut by_name = HashMap::new();
        let mut rules = Vec::new();
        for declaration in &policy.declarations {
            match &declaration.kind {
                DeclarationKind::Role(role) => {
                    by_name.entry(role.name.value.as_str()).or_insert(role);
                }
                DeclarationKind::Rule(rule) => {
                    if let Some(rule) = node_rule(declaration, rule, phases)? {
                        rules.push(rule);
                    }
                }
                DeclarationKind::Phases(_) | DeclarationKind::Current(_) => {}
            }
        }
        Ok(Self {
            rules,
            roles: by_name,
            phases,
        })
    }

    /// What the rules that apply to `node` say of `acceptances`: the
    /// acceptances that count for it, one per reviewer.
    pub(crate) fn judge<'r>(&self, node: &ViewNode, acceptances: &[&'r Record]) -> Verdict<'r> {
        let applying: Vec<&NodeRule<'a>> = self
            .rules
            .iter()
            .filter(|rule| {
                node.side == Some(rule.side) && select::selects_node(rule.selector, node)
            })
            .collect();
        let mut unmet = Vec::new();
        for rule in &applying {
            let kept: Vec<&Record> = acceptances
                .iter()
                .copied()
                .filter(|record| self.keeps(rule.rule, record))
                .collect();
            // A rule on nodes without `require:` is an error of `inka
            // check`; until it is mended it asks for what cannot be given.
            let met = rule
                .rule
                .require
                .as_ref()
                .is_some_and(|require| self.met(&require.value, &kept, node));
            if !met {
                unmet.push(rule.heading.clone());
            }
        }
        let kept = acceptances
            .iter()
            .copied()
            .filter(|record| applying.iter().all(|rule| self.keeps(rule.rule, record)))
            .collect();
        Verdict {
            applies: !applying.is_empty(),
            unmet,
            kept,
        }
    }

    /// Whether the filters of `rule` keep `record`. A rule without `only:`
    /// keeps every record.
    fn keeps(&self, rule: &Rule, record: &Record) -> bool {
        let Some(only) = &rule.only else {
            return true;
        };
        only.value
            .iter()
            .all(|filter: &Entry<Filter>| self.filter_keeps(&filter.value, record))
    }

    fn filter_keeps(&self, filter: &Filter, record: &Record) -> bool {
        match filter {
            // Recorded in the current phase. A project without phases has
            // no current phase, and keeps nothing by it.
            Filter::Fresh(None) => self.phases.current() == Some(record.phase()),
            // Recorded in `p` or a later phase. A record whose phase the
            // order does not list cannot be shown to be that late, and is
            // left out.
            Filter::Fresh(Some(phase)) => {
                match (
                    self.phases.ordinal(record.phase()),
                    self.phases.ordinal(phase),
                ) {
                    (Some(recorded), Some(from)) => recorded >= from,
                    _ => false,
                }
            }
            // Its signature is verified: it is signed, and its certificate
            // was read as it was verified when the records were loaded.
            Filter::Signed => record.signature().is_some() && record.signer().is_some(),
            Filter::Frontend(names) => names.iter().any(|name| name == record.frontend().name()),
        }
    }

    /// Whether `expr` holds of the reviewers of `set`, one per record.
    fn met(&self, expr: &Expr, set: &[&Record], node: &ViewNode) -> bool {
        match expr {
            Expr::Or(operands) => operands.iter().any(|operand| self.met(operand, set, node)),
            Expr::And(operands) => operands.iter().all(|operand| self.met(operand, set, node)),
            Expr::Atom(atom) => self.atom(&atom.value, set, node),
        }
    }

    fn atom(&self, atom: &Atom, set: &[&Record], node: &ViewNode) -> bool {
        match atom {
            Atom::Any(count) => at_least(set.len(), *count),
            Atom::Role { name, count } => {
                let holding = self.roles.get(name.as_str()).map_or(0, |role| {
                    set.iter().filter(|record| holds_role(role, record)).count()
                });
                at_least(holding, count.unwrap_or(1))
            }
            Atom::Including(member) => set.iter().any(|record| is_member(member, record)),
            Atom::Owner(Owner::Node) => set.iter().any(|record| {
                self.roles.values().any(|role| {
                    role.tags.iter().any(|tag| node.tags.contains(&tag.value))
                        && holds_role(role, record)
                })
            }),
            // `owner(hold)` and `holder` speak of a hold, which a rule on
            // nodes does not have: `inka check` rejects them outside a
            // `release` rule. `forbidden` is never met.
            Atom::Owner(Owner::Hold) | Atom::Holder | Atom::Forbidden => false,
        }
    }
}

/// The rule `declaration` declares, when it is a rule on nodes that asks for
/// acceptances and its `when` holds in the current phase of `phases`.
fn node_rule<'a>(
    declaration: &'a Declaration,
    rule: &'a Rule,
    phases: &PhaseOrder,
) -> Result<Option<NodeRule<'a>>, EvalError> {
    // Every phase the rule names is checked, whether or not it applies now:
    // a rule cannot be quietly read as not applying for a phase it misspells.
    if let Some(only) = &rule.only {
        for filter in &only.value {
            if let Filter::Fresh(Some(phase)) = &filter.value {
                known(phases, phase)?;
            }
        }
    }
    let side = match rule.label.value {
        Label::Accept => Side::Pro,
        Label::Resolved => Side::Con,
        Label::Release | Label::Hold => return Ok(None),
    };
    let Target::Nodes(selector) = &rule.target.value else {
        return Ok(None);
    };
    if let Some(when) = &rule.when {
        let named = known(phases, &when.value.phase.value)?;
        let Some(current) = phases.current_ordinal() else {
            return Ok(None);
        };
        let holds = match when.value.compare {
            Compare::Less => current < named,
            Compare::LessEqual => current <= named,
            Compare::Equal => current == named,
            Compare::GreaterEqual => current >= named,
            Compare::Greater => current > named,
        };
        if !holds {
            return Ok(None);
        }
    }
    Ok(Some(NodeRule {
        rule,
        selector,
        side,
        heading: canonical::heading(declaration),
    }))
}

/// The position of `phase` in the declared order.
fn known(phases: &PhaseOrder, phase: &str) -> Result<usize, EvalError> {
    phases
        .ordinal(phase)
        .ok_or_else(|| EvalError::UnknownPolicyPhase {
            phase: phase.to_owned(),
        })
}

fn at_least(count: usize, required: u32) -> bool {
    usize::try_from(required).is_ok_and(|required| count >= required)
}

/// Whether the reviewer of `record` holds `role`.
///
/// This is the one place a reviewer's roles are looked up. For now they are
/// read from the policy in the file, for every record. The design reads
/// them from the version of the policy the record's `policy_hash` names
/// ("Rules from now, roles from then"), which needs the record v3 and the
/// stored versions of the policy; when they are there, the version is looked
/// up here, and nothing else changes.
fn holds_role(role: &Role, record: &Record) -> bool {
    role.members
        .iter()
        .any(|member| is_member(&member.value, record))
}

/// Whether the reviewer of `record` is `member`.
///
/// A member named by name is matched by the reviewer name of a record,
/// signed or not, as the counting compares names ([`same_name`]). A member
/// named by `id(...)` is matched by a signed record whose certificate names
/// that provider and number; that is not read yet, so no record is such a
/// member.
fn is_member(member: &Member, record: &Record) -> bool {
    match member {
        Member::Name(name) => same_name(name, record.approver()),
        Member::Account { .. } => false,
    }
}

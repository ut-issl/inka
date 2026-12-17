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
//! The rules on holds are read here as well ([`HoldRules`]): a `release`
//! rule says whose releases end a hold, and a `hold` rule which holds stop
//! the nodes it selects (`policy-language.md` → Holds). Where a hold is in
//! force, the expiry of `until:` and evidence are not read here: they stay
//! as the counting and the evaluation decide them.

use std::collections::HashMap;

use serde::Serialize;

use crate::counting::same_approver;
use crate::eval::{EvalError, PhaseOrder};
use crate::graph::Side;
use crate::record::v2::{Record, same_name};
use crate::view::ViewNode;

use super::ast::{
    Atom, Compare, Declaration, DeclarationKind, Entry, Expr, Filter, Label, Member, Owner, Policy,
    Role, Rule, Selector, Target,
};
use super::{canonical, print, select};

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
    /// The acceptances the filters of a rule that applies leave out, each
    /// with every such rule, in the order of the acceptances. One a rule
    /// leaves out counts for nothing under that rule, though another may
    /// keep it.
    pub left_out: Vec<(&'r Record, Vec<LeftOut>)>,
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
        let mut rules = Vec::new();
        for (declaration, rule) in rules_of(policy) {
            let Some(applying) = applying(declaration, rule, phases)? else {
                continue;
            };
            let side = match rule.label.value {
                Label::Accept => Side::Pro,
                Label::Resolved => Side::Con,
                Label::Release | Label::Hold => continue,
            };
            rules.push(NodeRule {
                rule,
                selector: applying.selector,
                side,
                heading: applying.heading,
            });
        }
        Ok(Self {
            rules,
            roles: roles_of(policy),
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
        let subject = Subject::Node(node);
        let mut unmet = Vec::new();
        for rule in &applying {
            let kept: Vec<&Record> = acceptances
                .iter()
                .copied()
                .filter(|record| keeps(rule.rule, record, self.phases))
                .collect();
            // A rule on nodes without `require:` is an error of `inka
            // check`; until it is mended it asks for what cannot be given.
            let met = rule
                .rule
                .require
                .as_ref()
                .is_some_and(|require| met(&require.value, &kept, &subject, &self.roles));
            if !met {
                unmet.push(rule.heading.clone());
            }
        }
        let mut kept = Vec::new();
        let mut left_out = Vec::new();
        for &record in acceptances {
            let rules: Vec<LeftOut> = applying
                .iter()
                .filter_map(|rule| leaves_out(rule.rule, &rule.heading, record, self.phases))
                .collect();
            if rules.is_empty() {
                kept.push(record);
            } else {
                left_out.push((record, rules));
            }
        }
        Verdict {
            applies: !applying.is_empty(),
            unmet,
            kept,
            left_out,
        }
    }
}

/// The rules of a policy on holds, as they apply in the current phase: the
/// `release` rules, which say whose releases end a hold, and the `hold`
/// rules, which say which holds stop the nodes they select
/// (`policy-language.md` → Holds).
#[derive(Debug)]
pub(crate) struct HoldRules<'a> {
    /// The `release` rules whose `when` holds, in the order of the file.
    release: Vec<OnHolds<'a>>,
    /// The `hold` rules whose `when` holds, in the order of the file.
    hold: Vec<OnHolds<'a>>,
    roles: HashMap<&'a str, &'a Role>,
    phases: PhaseOrder,
}

/// One rule on holds, with the heading blame names it by.
#[derive(Debug)]
struct OnHolds<'a> {
    rule: &'a Rule,
    selector: &'a Selector,
    heading: String,
}

impl<'a> HoldRules<'a> {
    /// The rules of `policy` on holds, in the current phase of `phases`.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::UnknownPolicyPhase`] when a `when` or a
    /// `fresh(p)` of a rule names a phase the declared order does not list.
    pub(crate) fn new(policy: &'a Policy, phases: PhaseOrder) -> Result<Self, EvalError> {
        let mut release = Vec::new();
        let mut hold = Vec::new();
        for (declaration, rule) in rules_of(policy) {
            let Some(applying) = applying(declaration, rule, &phases)? else {
                continue;
            };
            let on_holds = OnHolds {
                rule,
                selector: applying.selector,
                heading: applying.heading,
            };
            match rule.label.value {
                Label::Release => release.push(on_holds),
                Label::Hold => hold.push(on_holds),
                Label::Accept | Label::Resolved => {}
            }
        }
        Ok(Self {
            release,
            hold,
            roles: roles_of(policy),
            phases,
        })
    }

    /// The headings of the `release` rules on `hold`, in force on the nodes
    /// `in_force_on`, that `releases`, the releases that refer to it, do not
    /// meet, in the order of the file. With none on the hold, none.
    ///
    /// A `release` rule is on a hold when its selector selects a node the
    /// hold is in force on — or, for a hold in force on none, the node it
    /// was placed on, with the kind, the id and the tags its record carries
    /// — and the hold was recorded with every tag after `held`. A rule is
    /// met when its requirement holds of the reviewers of the releases its
    /// filters keep, one per reviewer.
    pub(crate) fn release(
        &self,
        hold: &Record,
        in_force_on: &[&ViewNode],
        releases: &[&Record],
    ) -> Vec<String> {
        let applying: Vec<&OnHolds<'a>> = self.release_rules_on(hold, in_force_on).collect();
        let subject = Subject::Hold { hold, in_force_on };
        let mut unmet = Vec::new();
        for rule in &applying {
            let kept = one_per_reviewer(
                releases
                    .iter()
                    .copied()
                    .filter(|record| keeps(rule.rule, record, &self.phases)),
            );
            // A `release` rule without `require:` is an error of `inka
            // check`; until it is mended it lets no one release.
            let met = rule
                .rule
                .require
                .as_ref()
                .is_some_and(|require| met(&require.value, &kept, &subject, &self.roles));
            if !met {
                unmet.push(rule.heading.clone());
            }
        }
        unmet
    }

    /// The releases of `releases`, which refer to `hold`, in force on the
    /// nodes `in_force_on`, that the filters of a `release` rule on the hold
    /// leave out, each with every such rule, in the order of `releases`.
    /// The rules on a hold are those [`HoldRules::release`] asks.
    pub(crate) fn releases_left_out<'r>(
        &self,
        hold: &Record,
        in_force_on: &[&ViewNode],
        releases: &[&'r Record],
    ) -> Vec<(&'r Record, Vec<LeftOut>)> {
        let applying: Vec<&OnHolds<'a>> = self.release_rules_on(hold, in_force_on).collect();
        releases
            .iter()
            .filter_map(|&record| {
                let rules: Vec<LeftOut> = applying
                    .iter()
                    .filter_map(|rule| leaves_out(rule.rule, &rule.heading, record, &self.phases))
                    .collect();
                (!rules.is_empty()).then_some((record, rules))
            })
            .collect()
    }

    /// The `release` rules on `hold`, in force on the nodes `in_force_on`,
    /// in the order of the file.
    fn release_rules_on<'s>(
        &'s self,
        hold: &'s Record,
        in_force_on: &'s [&'s ViewNode],
    ) -> impl Iterator<Item = &'s OnHolds<'a>> {
        self.release.iter().filter(move |rule| {
            rule.rule
                .held
                .iter()
                .all(|tag| hold.tags().contains(&tag.value))
                && selects_hold(rule.selector, hold, in_force_on)
        })
    }

    /// The `hold` rules on `node` whose filters leave `hold` out, in the
    /// order of the file: `hold` stops `node`, a node it is in force on,
    /// only when there is none. With no `hold` rule on the node, every hold
    /// does.
    pub(crate) fn left_out_by(&self, hold: &Record, node: &ViewNode) -> Vec<LeftOut> {
        self.hold
            .iter()
            .filter(|rule| select::selects_node(rule.selector, node))
            .filter_map(|rule| leaves_out(rule.rule, &rule.heading, hold, &self.phases))
            .collect()
    }
}

/// A rule whose filters leave a record out of what counts under it: a
/// `hold` rule a hold does not pass, or an `accept`, `resolved` or
/// `release` rule an acceptance or a release does not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct LeftOut {
    /// The heading of the rule in canonical form.
    pub rule: String,
    /// The filters of its `only:` the record does not pass, as written.
    pub filters: Vec<String>,
}

/// The rule `rule`, by its heading `heading`, when its filters leave
/// `record` out, with the filters it does not pass; `None` when they keep
/// it, as a rule without `only:` keeps every record.
fn leaves_out(rule: &Rule, heading: &str, record: &Record, phases: &PhaseOrder) -> Option<LeftOut> {
    let only = rule.only.as_ref()?;
    let filters: Vec<String> = only
        .value
        .iter()
        .filter(|filter| !filter_keeps(&filter.value, record, phases))
        .map(|filter| print::filter(&filter.value))
        .collect();
    (!filters.is_empty()).then(|| LeftOut {
        rule: heading.to_owned(),
        filters,
    })
}

/// Whether `selector` selects a node `hold` stands at: one of
/// `in_force_on`, the nodes it is in force on, or, when it is in force on
/// none, the node it was placed on, as its record describes it.
fn selects_hold(selector: &Selector, hold: &Record, in_force_on: &[&ViewNode]) -> bool {
    if in_force_on.is_empty() {
        return select::selects_recorded(
            selector,
            hold.target().kind(),
            hold.target().id(),
            hold.tags(),
        );
    }
    in_force_on
        .iter()
        .any(|node| select::selects_node(selector, node))
}

/// `records`, the first of each reviewer only, as the counting tells
/// reviewers apart ([`same_approver`]): a reviewer is one member of the set
/// a requirement is asked of, however often they recorded.
fn one_per_reviewer<'r>(records: impl Iterator<Item = &'r Record>) -> Vec<&'r Record> {
    let mut kept: Vec<&Record> = Vec::new();
    for record in records {
        if !kept.iter().any(|earlier| same_approver(earlier, record)) {
            kept.push(record);
        }
    }
    kept
}

/// What a requirement is asked about: a node, for the rules that ask for
/// its acceptances, or a hold, for the rules that say who may release it.
#[derive(Debug, Clone, Copy)]
enum Subject<'s> {
    Node(&'s ViewNode),
    Hold {
        hold: &'s Record,
        /// The nodes the hold is in force on.
        in_force_on: &'s [&'s ViewNode],
    },
}

/// Every rule of `policy`, with the declaration that declares it, in the
/// order of the file.
fn rules_of(policy: &Policy) -> impl Iterator<Item = (&Declaration, &Rule)> {
    policy
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Rule(rule) => Some((declaration, &**rule)),
            DeclarationKind::Role(_) | DeclarationKind::Phases(_) | DeclarationKind::Current(_) => {
                None
            }
        })
}

/// Each role of `policy` by name: the first declaration of a name, as `inka
/// check` reads a name declared twice.
fn roles_of(policy: &Policy) -> HashMap<&str, &Role> {
    let mut by_name = HashMap::new();
    for declaration in &policy.declarations {
        if let DeclarationKind::Role(role) = &declaration.kind {
            by_name.entry(role.name.value.as_str()).or_insert(role);
        }
    }
    by_name
}

/// Whether the filters of `rule` keep `record`. A rule without `only:`
/// keeps every record.
fn keeps(rule: &Rule, record: &Record, phases: &PhaseOrder) -> bool {
    let Some(only) = &rule.only else {
        return true;
    };
    only.value
        .iter()
        .all(|filter: &Entry<Filter>| filter_keeps(&filter.value, record, phases))
}

fn filter_keeps(filter: &Filter, record: &Record, phases: &PhaseOrder) -> bool {
    match filter {
        // Recorded in the current phase. A project without phases has no
        // current phase, and keeps nothing by it. A record v3 that names no
        // phase was recorded in none: neither `fresh` nor `fresh(p)` keeps
        // it.
        Filter::Fresh(None) => record
            .phase()
            .is_some_and(|recorded| phases.current() == Some(recorded)),
        // Recorded in `p` or a later phase. A record whose phase the order
        // does not list cannot be shown to be that late, and is left out.
        Filter::Fresh(Some(phase)) => {
            match (
                record.phase().and_then(|recorded| phases.ordinal(recorded)),
                phases.ordinal(phase),
            ) {
                (Some(recorded), Some(from)) => recorded >= from,
                _ => false,
            }
        }
        // Its signature is verified: it is signed, and its certificate was
        // read as it was verified when the records were loaded.
        Filter::Signed => record.signature().is_some() && record.signer().is_some(),
        Filter::Frontend(names) => names.iter().any(|name| name == record.frontend().name()),
    }
}

/// Whether `expr` holds of the reviewers of `set`, one per record, asked
/// about `subject`.
fn met(expr: &Expr, set: &[&Record], subject: &Subject<'_>, roles: &HashMap<&str, &Role>) -> bool {
    match expr {
        Expr::Or(operands) => operands
            .iter()
            .any(|operand| met(operand, set, subject, roles)),
        Expr::And(operands) => operands
            .iter()
            .all(|operand| met(operand, set, subject, roles)),
        Expr::Atom(atom) => atom_met(&atom.value, set, subject, roles),
    }
}

fn atom_met(
    atom: &Atom,
    set: &[&Record],
    subject: &Subject<'_>,
    roles: &HashMap<&str, &Role>,
) -> bool {
    // Whether a reviewer of the set holds a role in charge of a tag for
    // which `tagged` answers.
    let owner = |tagged: &dyn Fn(&str) -> bool| {
        set.iter().any(|record| {
            roles.values().any(|role| {
                role.tags.iter().any(|tag| tagged(&tag.value)) && holds_role(role, record)
            })
        })
    };
    match (atom, subject) {
        (Atom::Any(count), _) => at_least(set.len(), *count),
        (Atom::Role { name, count }, _) => {
            let holding = roles.get(name.as_str()).map_or(0, |role| {
                set.iter().filter(|record| holds_role(role, record)).count()
            });
            at_least(holding, count.unwrap_or(1))
        }
        (Atom::Including(member), _) => set.iter().any(|record| is_member(&member.value, record)),
        (Atom::Owner(Owner::Node), Subject::Node(node)) => {
            owner(&|tag| node.tags.iter().any(|carried| carried == tag))
        }
        // In a `release` rule, a tag of any node the hold is in force on.
        (Atom::Owner(Owner::Node), Subject::Hold { in_force_on, .. }) => owner(&|tag| {
            in_force_on
                .iter()
                .any(|node| node.tags.iter().any(|carried| carried == tag))
        }),
        // A tag the hold was recorded with: those of the node it was placed
        // on, at that time.
        (Atom::Owner(Owner::Hold), Subject::Hold { hold, .. }) => {
            owner(&|tag| hold.tags().iter().any(|carried| carried == tag))
        }
        // The reviewer who placed the hold released it, told apart as the
        // counting tells reviewers apart.
        (Atom::Holder, Subject::Hold { hold, .. }) => {
            set.iter().any(|record| same_approver(record, hold))
        }
        // `owner(hold)` and `holder` speak of a hold, which a rule on nodes
        // does not have: `inka check` rejects them outside a `release` rule.
        // `forbidden` is never met.
        (Atom::Owner(Owner::Hold) | Atom::Holder, Subject::Node(_)) | (Atom::Forbidden, _) => false,
    }
}

/// A rule on nodes that applies in the current phase, with what is read of
/// it to select what it applies to.
struct Applying<'a> {
    selector: &'a Selector,
    /// The heading in canonical form, by which a rule is told apart.
    heading: String,
}

/// The rule `declaration` declares, when it selects nodes and its `when`
/// holds in the current phase of `phases`.
fn applying<'a>(
    declaration: &'a Declaration,
    rule: &'a Rule,
    phases: &PhaseOrder,
) -> Result<Option<Applying<'a>>, EvalError> {
    // Every phase the rule names is checked, whether or not it applies now:
    // a rule cannot be quietly read as not applying for a phase it misspells.
    if let Some(only) = &rule.only {
        for filter in &only.value {
            if let Filter::Fresh(Some(phase)) = &filter.value {
                known(phases, phase)?;
            }
        }
    }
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
    Ok(Some(Applying {
        selector,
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

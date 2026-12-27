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
//! set, and may satisfy several predicates of it. The releases of a hold do
//! not: a reviewer may have released it more than once, under versions of
//! the policy that give them different roles. A predicate therefore counts
//! reviewers and not records, and a reviewer satisfies it by any one of
//! their records the filters keep.
//!
//! The rules on holds are read here as well ([`HoldRules`]): a `release`
//! rule says whose releases end a hold, and a `hold` rule which holds stop
//! the nodes it selects (`policy-language.md` → Holds). Where a hold is in
//! force, the expiry of `until:` and evidence are not read here: they stay
//! as the counting and the evaluation decide them.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;

use crate::counting::same_reviewer;
use crate::eval::{EvalError, PhaseOrder};
use crate::graph::Side;
use crate::hash::ViewHash;
use crate::record::node::{Frontend, Record, same_name};
use crate::record::part::PartRecord;
use crate::view::ViewNode;

use super::ast::{
    Atom, Compare, Declaration, DeclarationKind, Entry, Expr, Filter, Label, Member, Owner, Part,
    Policy, Role, Rule, Selector, Target,
};
use super::select::PolicyPart;
use super::{canonical, print, select};

/// The roles of every formal version of the policy, by the hash of the
/// version: what the roles of a reviewer are read from
/// (`policy-language.md` → Reviewing the policy, Rules from now, roles from
/// then).
///
/// A record names a version with its `policy_hash`, and its reviewer holds
/// the roles that version gives them. A version that is not formal is not
/// here, so a record that names one holds no role, and neither does one that
/// names none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Roles {
    /// For each formal version, by its hash, each role by name: the first
    /// declaration of a name, as `inka check` reads a name declared twice.
    /// The key is the digest and not its spelling: a record may spell the
    /// hex digits of the version it names in either case.
    by_version: HashMap<ViewHash, HashMap<String, Role>>,
}

impl Roles {
    /// Adds the roles of `policy`, a formal version named by `hash`.
    pub(crate) fn add(&mut self, hash: ViewHash, policy: &Policy) {
        let mut by_name = HashMap::new();
        for declaration in &policy.declarations {
            if let DeclarationKind::Role(role) = &declaration.kind {
                by_name
                    .entry(role.name.value.clone())
                    .or_insert_with(|| role.clone());
            }
        }
        self.by_version.insert(hash, by_name);
    }

    /// The roles of the version `record` names, by name; none when it names
    /// no version, or one that is not formal.
    fn then<R: Counted>(&self, record: &R) -> Option<&HashMap<String, Role>> {
        self.by_version.get(&record.policy_version()?)
    }
}

/// What the counting by rules reads of a record, on a node or on a part of
/// the policy: a rule is asked of both in the same way.
pub(crate) trait Counted {
    /// The reviewer name the record was made under.
    fn reviewer(&self) -> &str;
    /// The phase it names.
    fn phase(&self) -> Option<&str>;
    /// Whether it is signed and its signature was verified.
    fn verified(&self) -> bool {
        self.account().is_some()
    }
    /// The account its verified certificate names, as the provider's name
    /// and the account's number; none when it is unsigned.
    fn account(&self) -> Option<(&str, &str)>;
    fn frontend(&self) -> Frontend;
    /// The version of the policy it names, as a digest.
    fn policy_version(&self) -> Option<ViewHash>;
    /// Whether it is from the reviewer who placed `hold`, a hold on a node.
    fn placed(&self, hold: &Record) -> bool;
    /// Whether it is from the reviewer of `other`, as the counting tells
    /// reviewers apart.
    fn same_reviewer(&self, other: &Self) -> bool;
}

impl Counted for Record {
    fn reviewer(&self) -> &str {
        Record::reviewer(self)
    }

    fn phase(&self) -> Option<&str> {
        Record::phase(self)
    }

    fn account(&self) -> Option<(&str, &str)> {
        self.signature()?;
        let signer = self.signer()?;
        Some((signer.provider().name(), signer.account()))
    }

    fn frontend(&self) -> Frontend {
        Record::frontend(self)
    }

    fn policy_version(&self) -> Option<ViewHash> {
        Record::policy_version(self)
    }

    fn placed(&self, hold: &Record) -> bool {
        same_reviewer(self, hold)
    }

    fn same_reviewer(&self, other: &Self) -> bool {
        same_reviewer(self, other)
    }
}

impl Counted for PartRecord {
    fn reviewer(&self) -> &str {
        PartRecord::reviewer(self)
    }

    fn phase(&self) -> Option<&str> {
        PartRecord::phase(self)
    }

    fn account(&self) -> Option<(&str, &str)> {
        self.signature()?;
        let signer = self.signer()?;
        Some((signer.provider().name(), signer.account()))
    }

    fn frontend(&self) -> Frontend {
        PartRecord::frontend(self)
    }

    fn policy_version(&self) -> Option<ViewHash> {
        PartRecord::policy_version(self)
    }

    // A record on a part is on no node, and a hold on a node is released by
    // records on nodes.
    fn placed(&self, _hold: &Record) -> bool {
        false
    }

    fn same_reviewer(&self, other: &Self) -> bool {
        super::formal::same_reviewer(self, other)
    }
}

/// The rules of a policy that ask for acceptances of nodes, as they apply
/// in the current phase.
#[derive(Debug)]
pub(crate) struct NodeRules<'a> {
    /// The `accept` and `resolved` rules on nodes whose `when` holds in the
    /// current phase, in the order of the file.
    rules: Vec<NodeRule<'a>>,
    /// The roles the reviewers of the records held, by the version each
    /// record names.
    roles: Arc<Roles>,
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
    /// The rules of `policy` on nodes, in the current phase of `phases`,
    /// asked of reviewers who hold the roles `held` gives them.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::UnknownPolicyPhase`] when a `when` or a
    /// `fresh(p)` of such a rule names a phase the declared order does not
    /// list: it cannot be compared, and `inka check` reports it.
    pub(crate) fn new(
        policy: &'a Policy,
        phases: &'a PhaseOrder,
        held: Arc<Roles>,
    ) -> Result<Self, EvalError> {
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
            roles: held,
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
                .filter(|record| keeps(rule.rule, *record, self.phases))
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
    /// The roles the reviewers of the records held, by the version each
    /// record names.
    roles: Arc<Roles>,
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
    /// The rules of `policy` on holds, in the current phase of `phases`,
    /// asked of reviewers who hold the roles `roles` gives them.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::UnknownPolicyPhase`] when a `when` or a
    /// `fresh(p)` of a rule names a phase the declared order does not list.
    pub(crate) fn new(
        policy: &'a Policy,
        phases: PhaseOrder,
        roles: Arc<Roles>,
    ) -> Result<Self, EvalError> {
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
            roles,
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
    /// filters keep. A reviewer is counted once for each predicate of the
    /// requirement, by any one of their releases that satisfies it: each
    /// release holds the roles of the version it names, so a release made
    /// before joining a role does not hide one made since, and one made
    /// while holding a role still counts after leaving it.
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
            let kept: Vec<&Record> = releases
                .iter()
                .copied()
                .filter(|record| keeps(rule.rule, *record, &self.phases))
                .collect();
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
    /// that never count `release`, a release of it, each with why, in the
    /// order of the file: none when every rule on the hold counts it, as
    /// when there is none (`policy-language.md` → Holds, Who may reattach).
    ///
    /// A rule counts a release when its filters keep it and a predicate of
    /// its requirement counts its reviewer ([`counts`]). A release no
    /// predicate counts changes nothing the rule reads, whoever else
    /// releases: it is the release of someone the rule does not let
    /// release.
    pub(crate) fn never_counting(
        &self,
        hold: &Record,
        in_force_on: &[&ViewNode],
        release: &Record,
    ) -> Vec<NotCounted> {
        let subject = Subject::Hold { hold, in_force_on };
        self.release_rules_on(hold, in_force_on)
            .filter_map(|rule| {
                let why = if let Some(left_out) =
                    leaves_out(rule.rule, &rule.heading, release, &self.phases)
                {
                    NeverCounts::LeftOut(left_out.filters)
                } else {
                    match &rule.rule.require {
                        // A `release` rule without `require:` lets no one
                        // release.
                        None => NeverCounts::NoRequirement,
                        Some(require) if counts(&require.value, release, &subject, &self.roles) => {
                            return None;
                        }
                        Some(require) => NeverCounts::NoPredicate(print::expr(&require.value)),
                    }
                };
                Some(NotCounted {
                    rule: rule.heading.clone(),
                    why,
                })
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

/// A `release` rule on a hold that never counts a release: the release
/// changes nothing the rule reads, whoever else releases the hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotCounted {
    /// The heading of the rule in canonical form.
    pub rule: String,
    /// Why the rule never counts the release.
    pub why: NeverCounts,
}

/// Why a `release` rule never counts a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NeverCounts {
    /// Its filters leave the release out: those of its `only:` the release
    /// does not pass, as written.
    LeftOut(Vec<String>),
    /// No predicate of its requirement, given as written, counts the
    /// reviewer of the release.
    NoPredicate(String),
    /// It has no `require:`, and lets no one release.
    NoRequirement,
}

impl std::fmt::Display for NotCounted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`{}` (", self.rule)?;
        match &self.why {
            NeverCounts::LeftOut(filters) => {
                write!(f, "only: {} leaves the release out", filters.join(", "))?;
            }
            NeverCounts::NoPredicate(require) => {
                write!(f, "no predicate of `{require}` counts this reviewer")?;
            }
            NeverCounts::NoRequirement => f.write_str("it has no `require:`")?,
        }
        f.write_str(")")
    }
}

/// The rule `rule`, by its heading `heading`, when its filters leave
/// `record` out, with the filters it does not pass; `None` when they keep
/// it, as a rule without `only:` keeps every record.
fn leaves_out<R: Counted>(
    rule: &Rule,
    heading: &str,
    record: &R,
    phases: &PhaseOrder,
) -> Option<LeftOut> {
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

/// How many reviewers `records` are from, as the counting tells reviewers
/// apart: a reviewer is one member of the set a requirement is asked of,
/// however often they recorded.
fn reviewers<'r, R: Counted + 'r>(records: impl Iterator<Item = &'r R>) -> usize {
    let mut counted: Vec<&R> = Vec::new();
    for record in records {
        if !counted.iter().any(|earlier| earlier.same_reviewer(record)) {
            counted.push(record);
        }
    }
    counted.len()
}

/// What a requirement is asked about: a node, for the rules that ask for
/// its acceptances, a hold, for the rules that say who may release it, or a
/// part of the policy, for the rules that say who accepts it.
#[derive(Debug, Clone, Copy)]
enum Subject<'s> {
    Node(&'s ViewNode),
    Part,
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

/// Whether the filters of `rule` keep `record`. A rule without `only:`
/// keeps every record.
fn keeps<R: Counted>(rule: &Rule, record: &R, phases: &PhaseOrder) -> bool {
    let Some(only) = &rule.only else {
        return true;
    };
    only.value
        .iter()
        .all(|filter: &Entry<Filter>| filter_keeps(&filter.value, record, phases))
}

fn filter_keeps<R: Counted>(filter: &Filter, record: &R, phases: &PhaseOrder) -> bool {
    match filter {
        // Recorded in the current phase. A project without phases has no
        // current phase, and keeps nothing by it. A record that names no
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
        Filter::Signed => record.verified(),
        Filter::Frontend(names) => names.iter().any(|name| name == record.frontend().name()),
    }
}

/// Whether `expr` holds of the reviewers of `set`, asked about `subject`,
/// each record holding the roles `roles` gives its reviewer. A reviewer
/// with more than one record in `set` is one reviewer, and satisfies a
/// predicate by any of them.
fn met<R: Counted>(expr: &Expr, set: &[&R], subject: &Subject<'_>, roles: &Roles) -> bool {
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

/// Whether a predicate of `expr` counts the reviewer of `record`, asked
/// about `subject`: whether `record` is one of the records the requirement
/// can be met by.
///
/// A predicate counts a reviewer when they are one of those it asks for:
/// `any(n)` everyone; `role(r, n)` whoever holds `r`; `including(a)` the
/// member `a`; `owner(...)` whoever holds a role in charge of such a tag;
/// `holder` whoever placed the hold; `forbidden` no one. That is the
/// predicate asked of this reviewer alone, with every number read as one.
/// `and` and `or` are not told apart: under `any(2) and holder` a second
/// reviewer is needed as the holder is. A record no predicate counts leaves
/// every predicate as it was, whatever the other records are, and so the
/// requirement.
fn counts<R: Counted>(expr: &Expr, record: &R, subject: &Subject<'_>, roles: &Roles) -> bool {
    match expr {
        Expr::Or(operands) | Expr::And(operands) => operands
            .iter()
            .any(|operand| counts(operand, record, subject, roles)),
        Expr::Atom(atom) => match &atom.value {
            Atom::Any(_) => true,
            Atom::Role { name, .. } => holders(roles, name, &[record]) > 0,
            other => atom_met(other, &[record], subject, roles),
        },
    }
}

fn atom_met<R: Counted>(atom: &Atom, set: &[&R], subject: &Subject<'_>, roles: &Roles) -> bool {
    // Whether a reviewer of the set held a role in charge of a tag for
    // which `tagged` answers.
    let owner = |tagged: &dyn Fn(&str) -> bool| {
        set.iter().any(|record| {
            roles.then(*record).is_some_and(|then| {
                then.values().any(|role| {
                    role.tags.iter().any(|tag| tagged(&tag.value)) && is_among(role, *record)
                })
            })
        })
    };
    match (atom, subject) {
        (Atom::Any(count), _) => at_least(reviewers(set.iter().copied()), *count),
        (Atom::Role { name, count }, _) => at_least(holders(roles, name, set), count.unwrap_or(1)),
        (Atom::Including(member), _) => set.iter().any(|record| is_member(&member.value, *record)),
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
        (Atom::Holder, Subject::Hold { hold, .. }) => set.iter().any(|record| record.placed(hold)),
        // The evaluation passed when an acceptance of the part was
        // recorded: the recording holds every acceptance of `current`
        // under a version that asks this to it, and the check against the
        // history holds the commit that adds one to it, so an acceptance
        // that counts says so by being there. It is not computed again
        // here: a later edit of the argument takes nothing back. Asked of
        // the part `current` alone, which is where a rule that asks it is
        // read ([`PartRules::new`]).
        (Atom::EvalClean, Subject::Part) => !set.is_empty(),
        // `owner(hold)` and `holder` speak of a hold, which a rule on nodes
        // or on the policy does not have, and `owner(node)` of a node, which
        // a part of the policy is not: `inka check` rejects them there, as
        // it rejects `eval-clean` in a rule on nodes or holds.
        // `forbidden` is never met.
        (Atom::Owner(Owner::Hold) | Atom::Holder, Subject::Node(_))
        | (Atom::Owner(_) | Atom::Holder, Subject::Part)
        | (Atom::EvalClean, Subject::Node(_) | Subject::Hold { .. })
        | (Atom::Forbidden, _) => false,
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
    let now = applies_now(rule, phases)?;
    let Target::Nodes(selector) = &rule.target.value else {
        return Ok(None);
    };
    Ok(now.then(|| Applying {
        selector,
        heading: canonical::heading(declaration),
    }))
}

/// Whether the `when` of `rule` holds in the current phase of `phases`; a
/// rule without one always applies.
pub(super) fn applies_now(rule: &Rule, phases: &PhaseOrder) -> Result<bool, EvalError> {
    // Every phase the rule names is checked, whether or not it applies now:
    // a rule cannot be quietly read as not applying for a phase it misspells.
    if let Some(only) = &rule.only {
        for filter in &only.value {
            if let Filter::Fresh(Some(phase)) = &filter.value {
                known(phases, phase)?;
            }
        }
    }
    let Some(when) = &rule.when else {
        return Ok(true);
    };
    let named = known(phases, &when.value.phase.value)?;
    let Some(current) = phases.current_ordinal() else {
        return Ok(false);
    };
    Ok(match when.value.compare {
        Compare::Less => current < named,
        Compare::LessEqual => current <= named,
        Compare::Equal => current == named,
        Compare::GreaterEqual => current >= named,
        Compare::Greater => current > named,
    })
}

/// The `accept policy` rules of one version of the policy, as they apply in
/// the `current` phase of that version: what the acceptances of the parts
/// of a version that replaces it must meet (`policy-language.md` →
/// Reviewing the policy, Who accepts which part).
#[derive(Debug)]
pub(crate) struct PartRules<'a> {
    rules: Vec<OnParts<'a>>,
    phases: &'a PhaseOrder,
}

/// One rule on parts of the policy, with the heading it is named by.
#[derive(Debug)]
struct OnParts<'a> {
    rule: &'a Rule,
    /// The parts it selects; `None` selects every part.
    part: Option<&'a Part>,
    heading: String,
    /// Whether the rule can be read: one that names a phase the version
    /// does not declare, or filters by a bare `fresh`, cannot be, and is
    /// met by nothing.
    read: bool,
    /// Whether its requirement asks `eval-clean`.
    eval_clean: bool,
}

impl<'a> PartRules<'a> {
    /// The rules of `policy` on its parts, in the current phase of `phases`,
    /// the phases `policy` declares.
    pub(crate) fn new(policy: &'a Policy, phases: &'a PhaseOrder) -> Self {
        let mut rules = Vec::new();
        for (declaration, rule) in rules_of(policy) {
            let Target::Policy(part) = &rule.target.value else {
                continue;
            };
            // A rule that names a phase its version does not declare is an
            // error of `inka check`. It is not read as not applying: a
            // version cannot be replaced past a rule that is misspelled.
            let read = match applies_now(rule, phases) {
                Ok(true) => true,
                Ok(false) => continue,
                Err(_) => false,
            };
            // Nor is a bare `fresh`, which `inka check` rejects in a rule
            // on the policy: a record on a part names the phase of the
            // version it accepts, which is not to be compared with the
            // `current` of this one. `fresh(p)` is read as on a node.
            let read = read
                && !rule.only.as_ref().is_some_and(|only| {
                    only.value
                        .iter()
                        .any(|filter| matches!(filter.value, Filter::Fresh(None)))
                });
            // Nor is `eval-clean` in a rule that selects another part than
            // `current`, or more parts than that one, which `inka check`
            // rejects: what it says is said of an acceptance of `current`.
            let eval_clean = rule
                .require
                .as_ref()
                .is_some_and(|require| asks_eval_clean(&require.value));
            let read = read && (!eval_clean || matches!(part, Some(Part::Current)));
            rules.push(OnParts {
                rule,
                part: part.as_ref(),
                heading: canonical::heading(declaration),
                read,
                eval_clean,
            });
        }
        Self { rules, phases }
    }

    /// Whether a rule on the part `current` asks `eval-clean`: an
    /// acceptance of that part that names this version is then recorded
    /// only while the evaluation passes (`policy-language.md` →
    /// `eval-clean`). A rule that asks it of other parts is an error of
    /// `inka check`, and is met by nothing: there is no acceptance to hold
    /// to it.
    pub(crate) fn ask_eval_clean_of_current(&self) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.eval_clean && matches!(rule.part, Some(Part::Current)))
    }

    /// The rules on `part` that `acceptances` do not meet, by their
    /// headings, in the order of the file, the reviewers holding the roles
    /// `roles` gives them; `None` when no rule is on the part, and the
    /// built-in `any(1)` is asked instead.
    ///
    /// The acceptances are those of the part that count, one per reviewer.
    pub(crate) fn unmet(
        &self,
        part: PolicyPart<'_>,
        acceptances: &[&PartRecord],
        roles: &Roles,
    ) -> Option<Unmet> {
        let mut on_it = self
            .rules
            .iter()
            .filter(|rule| select::selects_part(rule.part, part))
            .peekable();
        on_it.peek()?;
        let mut unmet = Unmet::default();
        for rule in on_it {
            let kept: Vec<&PartRecord> = acceptances
                .iter()
                .copied()
                .filter(|record| keeps(rule.rule, *record, self.phases))
                .collect();
            // A rule without `require:` is an error of `inka check`;
            // until it is mended it asks for what cannot be given.
            let met = rule.read
                && rule
                    .rule
                    .require
                    .as_ref()
                    .is_some_and(|require| met(&require.value, &kept, &Subject::Part, roles));
            if !met {
                unmet.rules.push(rule.heading.clone());
                // What `eval-clean` reads: an acceptance the rule counts.
                // A rule that is not read is met by nothing, whatever is
                // recorded, and is not said to wait for an acceptance.
                unmet.eval_clean |= rule.read && rule.eval_clean && kept.is_empty();
            }
        }
        Some(unmet)
    }
}

/// What the acceptances of a part do not meet ([`PartRules::unmet`]).
#[derive(Debug, Default)]
pub(crate) struct Unmet {
    /// The headings of the rules that are not met, in the order of the
    /// file. Empty when every rule on the part is met.
    pub rules: Vec<String>,
    /// Whether one of those rules asks `eval-clean` and no acceptance it
    /// counts is recorded: one is recorded once the evaluation passes.
    pub eval_clean: bool,
}

/// Whether `expr` asks `eval-clean`, anywhere in it.
pub(crate) fn asks_eval_clean(expr: &Expr) -> bool {
    match expr {
        Expr::Or(operands) | Expr::And(operands) => operands.iter().any(asks_eval_clean),
        Expr::Atom(atom) => atom.value == Atom::EvalClean,
    }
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

/// The number of reviewers of `set` who held the role named `name`.
///
/// This is the one place a reviewer's roles are looked up. They are read
/// from the version of the policy the record names with its `policy_hash`,
/// and not from the policy in the file ("Rules from now, roles from then"):
/// a role is found by its name in that version, with the members it had
/// there. An acceptance by someone who has since left a role still counts
/// for it, and one given before joining it does not. A record that names no
/// version, or one that is not formal, holds no role.
///
/// A member named by `id(...)` is one reviewer: the records that hold the
/// role by their account count once for each account, under whatever names
/// they were signed. The others hold it by their name, and are told apart as
/// the counting tells reviewers apart. An account that a record holding the
/// role by name carries too is counted there and not again. The number
/// never falls when a record is added: a record by account adds its account
/// or nothing, and a record by name adds a reviewer where it takes over an
/// account.
fn holders<R: Counted>(roles: &Roles, name: &str, set: &[&R]) -> usize {
    let mut accounts: Vec<(&str, &str)> = Vec::new();
    let mut by_name: Vec<&R> = Vec::new();
    for record in set.iter().copied() {
        let Some(role) = roles.then(record).and_then(|then| then.get(name)) else {
            continue;
        };
        match record.account() {
            Some(account) if names_account(role, account) => {
                if !accounts.contains(&account) {
                    accounts.push(account);
                }
            }
            _ if is_among(role, record) => by_name.push(record),
            _ => {}
        }
    }
    let by_account_alone = accounts
        .iter()
        .filter(|account| {
            !by_name
                .iter()
                .any(|record| record.account() == Some(**account))
        })
        .count();
    by_account_alone + reviewers(by_name.into_iter())
}

/// Whether a member of `role` is `account`, named by `id(...)`.
fn names_account(role: &Role, account: (&str, &str)) -> bool {
    role.members.iter().any(|member| match &member.value {
        Member::Account { provider, number } => (provider.as_str(), number.as_str()) == account,
        Member::Name(_) => false,
    })
}

/// Whether the reviewer of `record` is among the members of `role`.
fn is_among<R: Counted>(role: &Role, record: &R) -> bool {
    role.members
        .iter()
        .any(|member| is_member(&member.value, record))
}

/// Whether the reviewer of `record` is `member`.
///
/// A member named by name is matched by the reviewer name of a record,
/// signed or not, as the counting compares names ([`same_name`]). A member
/// named by `id(...)` is matched by a signed record whose verified
/// certificate names that provider and that number, under whatever name:
/// the number is compared as it is written, digit for digit.
fn is_member<R: Counted>(member: &Member, record: &R) -> bool {
    match member {
        Member::Name(name) => same_name(name, record.reviewer()),
        Member::Account { provider, number } => {
            record.account() == Some((provider.as_str(), number.as_str()))
        }
    }
}

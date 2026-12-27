//! What a rule changes (`docs/en/design/policy-language.md` → Reviewing the
//! policy, Where): for each rule of two versions of a policy, the nodes it
//! selects in the argument as it reads now, and the nodes whose requirement
//! differs between the version replaced and the one in the file, each with
//! the requirement before and after.
//!
//! A rule is told apart by its heading, and the heading carries the
//! selector: a rule whose selector was edited is one rule removed and one
//! added. What a rule asks of a node therefore changes in four ways only.
//! The rule is in one version and not in the other; its body differs; its
//! `when` holds under the `current` of one version and not of the other;
//! or it has the filter `fresh`, which keeps the records of the current
//! phase, and `current` differs. Each is read by asking both versions the
//! same question of every node: which rules of the label apply to it, and
//! what does each ask.
//!
//! This reads the argument and two policies and nothing else: no record,
//! and no result of the evaluation. It says what is asked, not whether it
//! is met.

use serde::Serialize;

use crate::eval::{EvalError, PhaseOrder};
use crate::graph::Side;
use crate::hash::ViewHash;
use crate::records::Records;
use crate::source::SourceMap;
use crate::view::{ArgumentView, Mode, ViewNode};

use super::ast::{Declaration, DeclarationKind, Filter, Label, Policy, Rule, Target};
use super::select::{self, PolicyPart};
use super::{canonical, count, print};

/// How many characters of a description its opening keeps.
const OPENING: usize = 80;

/// What became of a rule between the version replaced and the one in the
/// file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RuleChange {
    /// The version replaced has no rule with this heading.
    Added,
    /// Both have it, and its canonical text differs: its body, or a
    /// comment on it.
    Changed,
    /// The version in the file has no rule with this heading.
    Removed,
    /// Both have it with the same canonical text. What it asks of a node
    /// can still differ, when `current` differs: its `when` holds under
    /// one only, or its filter `fresh` is read against another phase.
    Same,
}

/// What one rule changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RuleEffect {
    /// The part the rule is, as a record names it: `rule:<heading>`.
    pub part: String,
    /// The heading in canonical form, by which a rule is told apart.
    pub heading: String,
    pub change: RuleChange,
    /// The nodes the rule selects in the argument as it reads now, by id,
    /// in the order of the view: those its selector matches, on the
    /// side its label is about. A removed rule selects what it selected.
    /// A rule on the parts of the policy selects no node.
    pub selects: Vec<String>,
    /// The parts of its own version an `accept policy` rule selects, as
    /// records name them; empty for a rule on nodes.
    pub selects_parts: Vec<String>,
    /// The nodes of which the rule asks something else than it did, in the
    /// order of the view.
    pub changed: Vec<NodeEffect>,
}

/// A node whose requirement differs, with the requirement before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct NodeEffect {
    pub id: String,
    pub mode: Mode,
    /// The opening of the node's description: its first line, cut short.
    pub opening: String,
    /// What the rules of the rule's label asked of the node in the version
    /// replaced, each rule that applied, in canonical order; empty when
    /// none did, and the built-in requirement was asked.
    pub before: Vec<Asked>,
    /// The same in the version in the file.
    pub after: Vec<Asked>,
}

/// What one rule asks where it applies, in canonical form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Asked {
    /// The heading of the rule.
    pub rule: String,
    /// Its requirement; a `hold` rule has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub require: Option<String>,
    /// Its filters.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
    pub only: Vec<String>,
    /// The phase its filter `fresh` keeps the records of: the `current` of
    /// its version. `None` when it has no such filter, or its version has
    /// no phases. `fresh(p)` names its phase itself, and is not read
    /// against `current`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub fresh_in: Option<String>,
}

/// Why the effect of the rules of a change could not be computed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EffectError {
    /// The version named as the one replaced is not among the stored
    /// versions, or its text does not read as a policy.
    #[error("the version {0} of the policy is not stored beside the records, or does not read")]
    NotStored(ViewHash),
    #[error(transparent)]
    Phase(#[from] EvalError),
}

/// What each rule changes between the stored version `replaced` and
/// `policy`, the version in the file, on the nodes of `view`. With no
/// version replaced — a first version, or a restart — every rule is added,
/// and what was asked before is the built-in requirement.
///
/// # Errors
///
/// Returns [`EffectError::NotStored`] when `replaced` names a version that
/// `records` does not hold as a policy that parses, and
/// [`EffectError::Phase`] when a rule of either version names a phase its
/// version does not declare.
pub fn of_change(
    view: &ArgumentView,
    policy: &Policy,
    records: &Records,
    replaced: Option<ViewHash>,
) -> Result<Vec<RuleEffect>, EffectError> {
    let before = match replaced {
        Some(hash) => Some(stored(records, hash).ok_or(EffectError::NotStored(hash))?),
        None => None,
    };
    Ok(effects(view, policy, before.as_ref())?)
}

/// The version stored under `hash` in `records`, parsed; `None` when it is
/// not stored or does not parse.
pub(crate) fn stored(records: &Records, hash: ViewHash) -> Option<Policy> {
    let (_, text) = records.versions().iter().find(|(name, _)| *name == hash)?;
    read(hash, text)
}

/// The version `hash`, whose canonical text is `text`, parsed; `None` when
/// the text does not parse.
pub(crate) fn read(hash: ViewHash, text: &str) -> Option<Policy> {
    let mut map = SourceMap::new();
    let file = map.add_file(format!("{hash}.inkapolicy").into(), text.to_owned());
    let parse = super::parse(file, text);
    parse.errors.is_empty().then_some(parse.policy)
}

/// What each rule changes between `replaced` and `policy` on the nodes of
/// `view`: the rules of `policy` in canonical order, then those only
/// `replaced` has, in its canonical order. `None` replaces no version.
///
/// # Errors
///
/// Returns [`EvalError::UnknownPolicyPhase`] when a rule of either version
/// names a phase its version does not declare.
pub fn effects(
    view: &ArgumentView,
    policy: &Policy,
    replaced: Option<&Policy>,
) -> Result<Vec<RuleEffect>, EvalError> {
    let after = Version::of(policy)?;
    let before = match replaced {
        Some(replaced) => Version::of(replaced)?,
        None => Version::default(),
    };
    let added_or_kept = after.rules.iter().map(|rule| {
        let change = match before.rule(&rule.heading) {
            None => RuleChange::Added,
            Some(old) if old.text == rule.text => RuleChange::Same,
            Some(_) => RuleChange::Changed,
        };
        (rule, &after, change)
    });
    let removed = before
        .rules
        .iter()
        .filter(|rule| after.rule(&rule.heading).is_none())
        .map(|rule| (rule, &before, RuleChange::Removed));
    Ok(added_or_kept
        .chain(removed)
        .map(|(rule, own, change)| RuleEffect {
            part: format!("rule:{}", rule.heading),
            heading: rule.heading.clone(),
            change,
            selects: view
                .nodes
                .iter()
                .filter(|node| rule.selects(node))
                .map(|node| node.id.clone())
                .collect(),
            selects_parts: own.parts_selected_by(rule),
            changed: view
                .nodes
                .iter()
                .filter(|node| {
                    before.asked_by(&rule.heading, node) != after.asked_by(&rule.heading, node)
                })
                .map(|node| NodeEffect {
                    id: node.id.clone(),
                    mode: node.mode,
                    opening: opening(&node.description),
                    before: before.asked_of(rule.label, node),
                    after: after.asked_of(rule.label, node),
                })
                .collect(),
        })
        .collect())
}

/// One version of a policy, as its rules are asked.
#[derive(Default)]
struct Version {
    /// The declarations in canonical order: what the parts are named from.
    declarations: Vec<Declaration>,
    /// The rules, in canonical order.
    rules: Vec<Ruled>,
}

/// One rule of a version.
struct Ruled {
    heading: String,
    label: Label,
    target: Target,
    /// Whether its `when` holds under the `current` of its version.
    applies: bool,
    asked: Asked,
    /// Its canonical text, comments included.
    text: String,
}

impl Version {
    fn of(policy: &Policy) -> Result<Self, EvalError> {
        // A version whose phases do not read is an error of `inka check`;
        // it is read as one without phases, as the evaluation reads it.
        let phases = super::phases(policy)
            .ok()
            .and_then(|phases| PhaseOrder::new(&phases).ok())
            .or_else(|| PhaseOrder::new(&crate::manifest::PhasesSection::default()).ok())
            .expect("a project without phases has an order");
        let sorted = canonical::sorted(policy);
        let mut rules = Vec::new();
        for declaration in &sorted.declarations {
            let DeclarationKind::Rule(rule) = &declaration.kind else {
                continue;
            };
            let heading = print::heading(declaration);
            rules.push(Ruled {
                label: rule.label.value,
                target: rule.target.value.clone(),
                applies: count::applies_now(rule, &phases)?,
                asked: asked(&heading, rule, &phases),
                text: print::declaration(declaration),
                heading,
            });
        }
        Ok(Self {
            declarations: sorted.declarations,
            rules,
        })
    }

    fn rule(&self, heading: &str) -> Option<&Ruled> {
        self.rules.iter().find(|rule| rule.heading == heading)
    }

    /// What the rule headed `heading` asks of `node` in this version;
    /// `None` when the version has no such rule, or it does not apply to
    /// the node.
    fn asked_by(&self, heading: &str, node: &ViewNode) -> Option<&Asked> {
        self.rule(heading)
            .filter(|rule| rule.applies && rule.selects(node))
            .map(|rule| &rule.asked)
    }

    /// What every rule of `label` that applies to `node` asks of it.
    fn asked_of(&self, label: Label, node: &ViewNode) -> Vec<Asked> {
        self.rules
            .iter()
            .filter(|rule| rule.label == label && rule.applies && rule.selects(node))
            .map(|rule| rule.asked.clone())
            .collect()
    }

    /// The parts of this version `rule`, an `accept policy` rule, selects.
    fn parts_selected_by(&self, rule: &Ruled) -> Vec<String> {
        let Target::Policy(part) = &rule.target else {
            return Vec::new();
        };
        self.declarations
            .iter()
            .filter(|declaration| {
                select::selects_part(part.as_ref(), PolicyPart::Declaration(declaration))
            })
            .map(canonical::part_name)
            .chain(select::selects_part(part.as_ref(), PolicyPart::List).then(|| "list".to_owned()))
            .collect()
    }
}

impl Ruled {
    /// Whether the rule selects `node`: its selector matches it, and the
    /// node is on the side the label is about. An `accept` rule is about
    /// the pro side and a `resolved` rule about the con side; a `release`
    /// and a `hold` rule are about the holds on a node of either.
    fn selects(&self, node: &ViewNode) -> bool {
        let Target::Nodes(selector) = &self.target else {
            return false;
        };
        let on_its_side = match self.label {
            Label::Accept => node.side == Some(Side::Pro),
            Label::Resolved => node.side == Some(Side::Con),
            Label::Release | Label::Hold => true,
        };
        on_its_side && select::selects_node(selector, node)
    }
}

/// What `rule`, headed `heading`, asks where it applies, in a version
/// whose phases are `phases`.
fn asked(heading: &str, rule: &Rule, phases: &PhaseOrder) -> Asked {
    let fresh = rule.only.as_ref().is_some_and(|only| {
        (only.value.iter()).any(|entry| matches!(entry.value, Filter::Fresh(None)))
    });
    Asked {
        fresh_in: fresh.then(|| phases.current().map(str::to_owned)).flatten(),
        rule: heading.to_owned(),
        require: rule
            .require
            .as_ref()
            .map(|require| print::expr(&require.value)),
        only: rule.only.as_ref().map_or_else(Vec::new, |only| {
            only.value
                .iter()
                .map(|entry| print::filter(&entry.value))
                .collect()
        }),
    }
}

/// The opening of `description`: its first line that says something, cut
/// to [`OPENING`] characters with an ellipsis when it is longer.
fn opening(description: &str) -> String {
    let line = description
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if line.chars().count() <= OPENING {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(OPENING - 1).collect();
    cut.push('…');
    cut
}

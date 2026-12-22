//! Which nodes a selector of a rule selects (`docs/en/design/policy-language.md`
//! → Rules, Selector).
//!
//! A node matches a selector when the mode and the pattern match, it carries
//! every tag listed, and it matches no pattern after `except`. This module
//! answers that for one node and nothing more, so that `inka check` (a
//! selector that selects nothing) and the counting by rules (which rules
//! apply to a node) read a selector in the same way. It also says which
//! parts of the policy an `accept policy [<part>]` rule selects
//! (→ Reviewing the policy, Who accepts which part).

use crate::ast::Block;
use crate::view::{self, ViewNode};

use super::ast::{Declaration, DeclarationKind, Mode, Part, Pattern, Selector, Target};

/// A part of a policy: one declaration, or the list of the headings of all
/// declarations.
#[derive(Debug, Clone, Copy)]
pub enum PolicyPart<'a> {
    Declaration(&'a Declaration),
    List,
}

/// Whether the part `part` of `accept policy [<part>]` selects `of`; `None`,
/// a rule with no part, selects every part.
///
/// `rule` alone selects every rule. With a pattern or tags it selects the
/// rules on nodes whose pattern lies within the pattern and whose selector
/// names every tag given; a rule on the policy has neither, so it is selected
/// by `rule` alone.
#[must_use]
pub fn selects_part(part: Option<&Part>, of: PolicyPart<'_>) -> bool {
    let Some(part) = part else {
        return true;
    };
    let declaration = match of {
        PolicyPart::List => return matches!(part, Part::List),
        PolicyPart::Declaration(declaration) => &declaration.kind,
    };
    match (part, declaration) {
        (Part::Role(name), DeclarationKind::Role(role)) => {
            name.as_ref().is_none_or(|name| *name == role.name.value)
        }
        (Part::Phases, DeclarationKind::Phases(_))
        | (Part::Current, DeclarationKind::Current(_)) => true,
        (Part::Rule { pattern, tags }, DeclarationKind::Rule(rule)) => match &rule.target.value {
            Target::Nodes(selector) => {
                pattern
                    .as_ref()
                    .is_none_or(|pattern| lies_within(&selector.pattern.value, pattern))
                    && tags
                        .iter()
                        .all(|tag| selector.tags.iter().any(|named| named.value == *tag))
            }
            Target::Policy(_) => pattern.is_none() && tags.is_empty(),
        },
        _ => false,
    }
}

/// Whether every node `inner` can match, `outer` matches too. Within a
/// namespace lie the ids under it, the namespace itself and those nested in
/// it; `*` lies within `*` only.
fn lies_within(inner: &Pattern, outer: &Pattern) -> bool {
    match (outer, inner) {
        (Pattern::All, _) => true,
        (Pattern::Id(_), _) => inner == outer,
        (Pattern::Namespace(_), Pattern::All) => false,
        (Pattern::Namespace(_), Pattern::Id(id)) => matches(outer, id),
        (Pattern::Namespace(namespace), Pattern::Namespace(nested)) => {
            nested == namespace || under(nested, namespace)
        }
    }
}

/// Whether the id or namespace `name` is under `namespace`: it starts with
/// the segments of `namespace` and has at least one more.
fn under(name: &str, namespace: &str) -> bool {
    name.strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with("::"))
}

/// Whether `selector` selects `block`. The block's id is its full,
/// namespace-qualified id, as the loader leaves it.
#[must_use]
pub fn selects<D>(selector: &Selector, block: &Block<D>) -> bool {
    let common = block.common();
    selects_by(selector, mode_of(block), &common.id.value, |tag| {
        common.tags.iter().any(|carried| carried.value == tag)
    })
}

/// Whether `selector` selects the node `node` of the argument's view, by
/// the same reading as [`selects`]: the counting by rules asks of the nodes
/// it evaluates, which are those of the view.
#[must_use]
pub fn selects_node(selector: &Selector, node: &ViewNode) -> bool {
    selects_by(selector, of_view(node.mode), &node.id, |tag| {
        node.tags.iter().any(|carried| carried == tag)
    })
}

/// Whether `selector` selects the node a hold record describes: of `mode`,
/// with the full id `id`, carrying `tags`. A `release` rule asks this of a
/// hold that is in force on no node of the current argument, by what its
/// record says of the node it was placed on.
#[must_use]
pub(crate) fn selects_recorded(
    selector: &Selector,
    mode: view::Mode,
    id: &str,
    tags: &[String],
) -> bool {
    selects_by(selector, of_view(mode), id, |tag| {
        tags.iter().any(|carried| carried == tag)
    })
}

/// The mode a selector names for the mode `mode` of the view.
fn of_view(mode: view::Mode) -> Mode {
    match mode {
        view::Mode::Objective => Mode::Objective,
        view::Mode::Structure => Mode::Structure,
        view::Mode::Bind => Mode::Bind,
        view::Mode::Fiat => Mode::Fiat,
    }
}

/// Whether `selector` selects a node of `mode` with the full id `id` that
/// carries the tags `carries` answers for.
fn selects_by(selector: &Selector, mode: Mode, id: &str, carries: impl Fn(&str) -> bool) -> bool {
    selector
        .mode
        .as_ref()
        .is_none_or(|selected| selected.value == mode)
        && matches(&selector.pattern.value, id)
        && selector.tags.iter().all(|tag| carries(&tag.value))
        && !selector
            .except
            .iter()
            .any(|entry| matches(&entry.value, id))
}

/// Whether `pattern` matches the node with the full id `id`: `*` matches
/// every node, a full id the node with that id only, and a namespace
/// (`power::*`) the nodes under it, nested ones included.
///
/// A namespace is compared by whole segments, as the ids are resolved:
/// `power::*` matches `power::bus` and `power::heritage::cell`, and neither
/// `powerful::bus` nor a node `power` at the root.
#[must_use]
pub fn matches(pattern: &Pattern, id: &str) -> bool {
    match pattern {
        Pattern::All => true,
        Pattern::Id(pattern) => pattern == id,
        Pattern::Namespace(namespace) => under(id, namespace),
    }
}

/// The mode a selector names for the discharge mode of `block`.
#[must_use]
pub fn mode_of<D>(block: &Block<D>) -> Mode {
    match block {
        Block::Objective(_) => Mode::Objective,
        Block::Structure(_) => Mode::Structure,
        Block::Bind(_) => Mode::Bind,
        Block::Fiat(_) => Mode::Fiat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::lexer::Lexer;
    use crate::parser::parse as parse_argument;
    use crate::policy::ast::{DeclarationKind, Target};
    use crate::policy::canonical;
    use crate::policy::parse as parse_policy;
    use crate::source::SourceMap;

    const ARGUMENT: &str = "\
objective root {
  ```
  r
  ```
  supporters: bus
}

structure bus #power #eps {
  ```
  b
  ```
  supporters: cell
}

fiat cell #power {
  ```
  c
  ```
}
";

    /// The blocks of `ARGUMENT`, with ids put under `namespace`.
    fn blocks(namespace: &str) -> Vec<Block> {
        let mut map = SourceMap::new();
        let file_id = map.add_file("a.inka".into(), ARGUMENT.to_owned());
        let tokens = Lexer::new(file_id, ARGUMENT).lex().expect("lexes");
        let mut parsed = parse_argument(file_id, &tokens);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        for block in &mut parsed.blocks {
            block.qualify(namespace);
        }
        parsed.blocks
    }

    /// The selector of the one rule `rule` is.
    fn selector(rule: &str) -> Selector {
        let mut map = SourceMap::new();
        let file_id = map.add_file("p.inkapolicy".into(), rule.to_owned());
        let parse = parse_policy(file_id, rule);
        assert!(parse.errors.is_empty(), "{:?}", parse.errors);
        match parse.policy.declarations.into_iter().next().map(|d| d.kind) {
            Some(DeclarationKind::Rule(rule)) => match rule.target.value {
                Target::Nodes(selector) => selector,
                Target::Policy(_) => panic!("expected a selector"),
            },
            other => panic!("expected a rule, got {other:?}"),
        }
    }

    /// The ids of the blocks `rule` selects, in block order.
    fn selected(rule: &str, namespace: &str) -> Vec<String> {
        let selector = selector(rule);
        blocks(namespace)
            .iter()
            .filter(|block| selects(&selector, block))
            .map(|block| block.common().id.value.clone())
            .collect()
    }

    /// The headings of the declarations of `policy` that the part of its
    /// last rule, an `accept policy <part>` rule, selects, in file order.
    fn parts_selected(policy: &str) -> Vec<String> {
        let mut map = SourceMap::new();
        let file_id = map.add_file("p.inkapolicy".into(), policy.to_owned());
        let parse = parse_policy(file_id, policy);
        assert!(parse.errors.is_empty(), "{:?}", parse.errors);
        let declarations = &parse.policy.declarations;
        let part = match declarations.last().map(|declaration| &declaration.kind) {
            Some(DeclarationKind::Rule(rule)) => match &rule.target.value {
                Target::Policy(Some(part)) => part,
                other => panic!("expected a rule on a part of the policy, got {other:?}"),
            },
            other => panic!("expected a rule, got {other:?}"),
        };
        assert!(!selects_part(Some(part), PolicyPart::List));
        declarations
            .iter()
            .filter(|declaration| selects_part(Some(part), PolicyPart::Declaration(declaration)))
            .map(canonical::heading)
            .collect()
    }

    /// Rules on a node, on every node and on the policy, before the rule
    /// under test.
    const RULES: &str = "\
accept cell { require: any(1) }
accept * { require: any(1) }
accept other { require: any(1) }
accept policy { require: any(1) }
accept policy role * { require: any(1) }
";

    #[test]
    fn a_part_with_an_id_selects_the_rules_on_that_node_only() {
        // Arrange, Act: `*` does not lie within `cell`, and `other` is
        // another node.
        let selected = parts_selected(&format!(
            "{RULES}accept policy rule cell {{ require: any(1) }}\n"
        ));

        // Assert
        assert_eq!(selected, ["accept cell"]);
    }

    #[test]
    fn a_part_with_a_star_selects_the_rules_on_nodes_and_none_on_the_policy() {
        // Arrange, Act
        let selected = parts_selected(&format!(
            "{RULES}accept policy rule * {{ require: any(1) }}\n"
        ));

        // Assert: a rule on the policy has no pattern, the rule under test
        // included.
        assert_eq!(selected, ["accept cell", "accept *", "accept other"]);
    }

    #[test]
    fn a_part_with_a_namespace_selects_the_rules_on_what_lies_within_it() {
        // Arrange, Act: an id under the namespace, the namespace itself and
        // one nested in it lie within; `*`, a node `power` at the root,
        // an enclosing namespace and one whose name only starts alike do not.
        let selected = parts_selected(
            "\
accept power::eps::bus { require: any(1) }
accept power::eps::* #eps { require: any(1) }
accept power::eps::heritage::* { require: any(1) }
accept * { require: any(1) }
accept power::eps { require: any(1) }
accept power::* { require: any(1) }
accept power::epsilon::* { require: any(1) }
accept policy { require: any(1) }
accept policy rule power::eps::* { require: any(1) }
",
        );

        // Assert
        assert_eq!(
            selected,
            [
                "accept power::eps::bus",
                "accept power::eps::* #eps",
                "accept power::eps::heritage::*"
            ]
        );
    }

    #[test]
    fn a_part_with_an_id_does_not_select_the_rule_on_its_namespace() {
        // Arrange, Act
        let selected = parts_selected(
            "\
accept power::* { require: any(1) }
accept power::bus { require: any(1) }
accept policy rule power::bus { require: any(1) }
",
        );

        // Assert
        assert_eq!(selected, ["accept power::bus"]);
    }

    /// The ids `pattern` matches among nodes at the root, under `power`,
    /// nested under it, and under a namespace whose name starts alike.
    fn matched(pattern: &str) -> Vec<&'static str> {
        let selector = selector(&format!("accept {pattern} {{ require: any(1) }}"));
        [
            "power",
            "bus",
            "power::bus",
            "power::heritage::cell",
            "power::heritage::old::cell",
            "powerful::bus",
            "eps::power::bus",
        ]
        .into_iter()
        .filter(|id| matches(&selector.pattern.value, id))
        .collect()
    }

    #[test]
    fn a_namespace_matches_every_node_under_it_and_no_other() {
        // Arrange, Act
        let ids = matched("power::*");

        // Assert: nested ones included; not the node `power` at the root,
        // nor a namespace that only starts with or ends in `power`.
        assert_eq!(
            ids,
            [
                "power::bus",
                "power::heritage::cell",
                "power::heritage::old::cell"
            ]
        );
    }

    #[test]
    fn a_nested_namespace_matches_the_nodes_under_it_only() {
        // Arrange, Act
        let ids = matched("power::heritage::*");

        // Assert
        assert_eq!(ids, ["power::heritage::cell", "power::heritage::old::cell"]);
    }

    #[test]
    fn a_namespace_selects_with_a_mode_and_tags_as_a_star_does() {
        // Arrange, Act: the ids are under `power::eps`.
        let all = selected("accept power::* { require: any(1) }", "power::eps");
        let narrowed = selected(
            "accept structure power::* #power { require: any(1) }",
            "power::eps",
        );
        let other = selected("accept thermal::* { require: any(1) }", "power::eps");

        // Assert
        assert_eq!(
            all,
            ["power::eps::root", "power::eps::bus", "power::eps::cell"]
        );
        assert_eq!(narrowed, ["power::eps::bus"]);
        assert!(other.is_empty(), "{other:?}");
    }

    #[test]
    fn except_a_namespace_takes_out_the_nodes_under_it() {
        // Arrange, Act: every node is under `power::heritage`, so nothing
        // is left; under `power::eps` nothing is taken out.
        let rule = "accept power::* except power::heritage::* { require: any(1) }";
        let heritage = selected(rule, "power::heritage");
        let eps = selected(rule, "power::eps");

        // Assert
        assert!(heritage.is_empty(), "{heritage:?}");
        assert_eq!(
            eps,
            ["power::eps::root", "power::eps::bus", "power::eps::cell"]
        );
    }

    #[test]
    fn a_star_selects_every_node() {
        // Arrange, Act
        let ids = selected("accept * { require: any(1) }", "");

        // Assert
        assert_eq!(ids, ["root", "bus", "cell"]);
    }

    #[test]
    fn a_mode_selects_the_nodes_of_that_mode_only() {
        // Arrange, Act
        let ids = selected("accept structure * { require: any(1) }", "");

        // Assert
        assert_eq!(ids, ["bus"]);
    }

    #[test]
    fn tags_select_the_nodes_that_carry_every_one() {
        // Arrange, Act
        let one = selected("accept * #power { require: any(1) }", "");
        let both = selected("accept * #power #eps { require: any(1) }", "");

        // Assert
        assert_eq!(one, ["bus", "cell"]);
        assert_eq!(both, ["bus"]);
    }

    #[test]
    fn a_full_id_selects_the_node_with_that_id_under_its_namespace() {
        // Arrange, Act: the ids are under `power`, so `bus` alone is no id.
        let full = selected("accept power::bus { require: any(1) }", "power");
        let short = selected("accept bus { require: any(1) }", "power");

        // Assert
        assert_eq!(full, ["power::bus"]);
        assert!(short.is_empty(), "{short:?}");
    }

    #[test]
    fn except_takes_out_the_nodes_it_names() {
        // Arrange, Act
        let ids = selected("accept * #power except cell, root { require: any(1) }", "");

        // Assert
        assert_eq!(ids, ["bus"]);
    }

    #[test]
    fn except_star_takes_out_every_node() {
        // Arrange, Act
        let ids = selected("accept * except * { require: any(1) }", "");

        // Assert
        assert!(ids.is_empty(), "{ids:?}");
    }
}

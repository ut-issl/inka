//! Which nodes a selector of a rule selects (`docs/en/design/policy-language.md`
//! → Rules, Selector).
//!
//! A node matches a selector when the mode and the pattern match, it carries
//! every tag listed, and it matches no pattern after `except`. This module
//! answers that for one node and nothing more, so that `inka check` (a
//! selector that selects nothing) and the counting by rules (which rules
//! apply to a node) read a selector in the same way.

use crate::ast::Block;
use crate::view::{self, ViewNode};

use super::ast::{Mode, Pattern, Selector};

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
/// every node, and a full id the node with that id only.
///
/// A pattern that names a namespace (`power::*`) will match the nodes under
/// it, nested ones included; the parser does not accept one yet.
#[must_use]
pub fn matches(pattern: &Pattern, id: &str) -> bool {
    match pattern {
        Pattern::All => true,
        Pattern::Id(pattern) => pattern == id,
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

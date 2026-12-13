//! Tags written twice on one block, which a project of format 3 rejects.
//!
//! In format 3 the tags of a node are part of its hash v3, as a list sorted
//! bytewise. A policy reads the tags of a node as a set, so `#eps #eps` asks
//! of a node what `#eps` does; were both accepted, the two spellings would
//! still be two contracts with two hashes. `inka check` rejects the
//! repetition instead, so the hash never sees one. Format 2 hashes no tag
//! and keeps accepting it.

use std::collections::HashSet;

use crate::ast::Block;
use crate::interpolate::RenderedDescription;
use crate::manifest::Format;
use crate::source::Error;

/// One error per tag a block writes again, anchored at the repetition, in
/// block order; none in a project of `format` 2.
#[must_use]
pub fn check(blocks: &[Block<RenderedDescription>], format: Format) -> Vec<Error> {
    match format {
        Format::V2 => Vec::new(),
        Format::V3 => blocks
            .iter()
            .flat_map(|block| {
                let mut seen = HashSet::new();
                block
                    .common()
                    .tags
                    .iter()
                    .filter(move |tag| !seen.insert(tag.value.as_str()))
                    .map(|tag| Error::new(tag.span, format!("duplicate tag `#{}`", tag.value)))
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;

    use crate::interpolate::interpolate;
    use crate::lexer::Lexer;
    use crate::parser::parse;
    use crate::source::SourceMap;

    /// Lexes, parses, and interpolates one synthetic file, the same pipeline
    /// the project loader runs.
    fn blocks(source: &str) -> Vec<Block<RenderedDescription>> {
        let mut map = SourceMap::new();
        let file_id = map.add_file("test.inka".into(), source.to_owned());
        let tokens = Lexer::new(file_id, source)
            .lex()
            .expect("test source should lex");
        let parsed = parse(file_id, &tokens);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        parsed
            .blocks
            .into_iter()
            .map(|block| {
                let rendered = interpolate(&block.common().description, &HashMap::new())
                    .expect("test source should interpolate");
                block.with_description(rendered)
            })
            .collect()
    }

    /// A fiat with tags written twice, and one whose tags are each written
    /// once, sharing a tag with the first.
    const SOURCE: &str = "\
fiat twice #eps #safety #eps #safety #eps {
  ```
  t
  ```
}
fiat once #eps #safety {
  ```
  o
  ```
}
";

    /// The text each error is anchored at, with its message.
    fn found(errors: &[Error]) -> Vec<(&'static str, &str)> {
        errors
            .iter()
            .map(|error| {
                let span = error.span.expect("anchored");
                (&SOURCE[span.start..span.end], error.message.as_str())
            })
            .collect()
    }

    #[test]
    fn reports_each_repetition_of_a_tag_at_the_repetition_in_format_3() {
        // Arrange
        let blocks = blocks(SOURCE);

        // Act
        let errors = check(&blocks, Format::V3);

        // Assert: every occurrence after the first, each at its own place;
        // the same tag on two blocks is no repetition.
        assert_eq!(
            found(&errors),
            [
                ("#eps", "duplicate tag `#eps`"),
                ("#safety", "duplicate tag `#safety`"),
                ("#eps", "duplicate tag `#eps`"),
            ]
        );
        let at = |tag: &str, nth: usize| {
            SOURCE
                .match_indices(tag)
                .nth(nth)
                .map(|(at, _)| at)
                .expect("the tag is written")
        };
        let starts: Vec<usize> = errors
            .iter()
            .map(|error| error.span.expect("anchored").start)
            .collect();
        assert_eq!(starts, [at("#eps", 1), at("#safety", 1), at("#eps", 2)]);
    }

    #[test]
    fn a_repeated_tag_is_not_reported_in_format_2() {
        // Arrange
        let blocks = blocks(SOURCE);

        // Act
        let errors = check(&blocks, Format::V2);

        // Assert
        assert_eq!(errors, [] as [Error; 0]);
    }
}

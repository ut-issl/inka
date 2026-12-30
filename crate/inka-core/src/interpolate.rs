//! One-pass `{$var}` and `{@id}` interpolation over description text.
//!
//! Interpolation runs before every other consumer of descriptions:
//! normalization, hashing, and display all operate on the rendered text.
//!
//! Three rules are deliberate and fixed:
//!
//! - Only the exact pattern `{$path}` is a value, where `path` is one or more
//!   names joined by `.` (`{$mass}`, `{$instrument.diameter_cm}`) and each
//!   name matches the identifier grammar `[A-Za-z_][A-Za-z0-9_-]*`. Anything
//!   else — `{$}`, `{$1a}`, `{$a.}`, an unterminated `{$` — is ordinary text,
//!   so no escape syntax is needed. The `.` separates path segments inside
//!   `{$...}` only and is unrelated to the `::` of namespaces.
//! - Only the exact pattern `{@id}` is a reference to an item, where `id` is
//!   an id as a list writes one: identifiers joined by `::`, with or without
//!   a leading `::` (`{@rw}`, `{@aocs::rw}`, `{@::rw}`). It expands to the
//!   display name of the item. Anything else — `{@}`, `{@a::}`, `{@ a}` — is
//!   ordinary text.
//! - Expansion is a single pass and never re-scans its own output. A value
//!   containing `{$...}` or `{@...}` stays literal, and so does a display
//!   name containing either; recursive expansion would need an occurs-check
//!   for little gain.

use std::collections::HashMap;

use crate::ast::Description;
use crate::source::{Error, Span};

/// A description after `{$var}` and `{@id}` expansion.
///
/// The pre-expansion `raw` text is deliberately not carried: every later pass
/// must see only the rendered text, and a type without `raw` cannot leak it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedDescription {
    rendered: String,
    references: Vec<String>,
    /// Where each reference stands in `rendered`, as a range of its bytes:
    /// one for each entry of `references`, in the same order.
    places: Vec<std::ops::Range<usize>>,
    span: Span,
}

impl RenderedDescription {
    /// The description text with every `{$var}` replaced by its value and
    /// every `{@id}` by the display name of its item.
    #[must_use]
    pub fn rendered(&self) -> &str {
        &self.rendered
    }

    /// The full id of the item each `{@id}` of the text names, one for each
    /// reference in the order they are written: an item referred to twice
    /// is here twice. Empty for a text rendered without items
    /// ([`interpolate`]).
    #[must_use]
    pub fn references(&self) -> &[String] {
        &self.references
    }

    /// Where the display name of each reference stands in
    /// [`rendered`](Self::rendered), as a range of its bytes: one for each
    /// entry of [`references`](Self::references), in the same order. The
    /// pass that expands the text notes them, so nothing has to find a
    /// display name in the text again.
    #[must_use]
    pub fn reference_places(&self) -> &[std::ops::Range<usize>] {
        &self.places
    }

    /// Span of the original fence content, for diagnostics about this
    /// description as a whole. Offsets within `rendered` cannot be mapped
    /// through it once an expansion changed the text length.
    #[must_use]
    pub fn span(&self) -> Span {
        self.span
    }
}

/// What the id of a `{@id}` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named<'a> {
    /// An item: its full id, and the display name the reference expands to.
    Item { id: &'a str, name: &'a str },
    /// A node of the argument, which a `{@id}` cannot refer to.
    Node,
    /// Nothing.
    Nothing,
}

/// Expands `{$var}` references in a description, and leaves every `{@id}` as
/// it is written.
///
/// This is for a caller that has the values but not the items: the formatter,
/// which only asks whether moving a fence changes how it reads. A reference
/// expands to one line of text wherever the fence stands, so it does not
/// decide that.
///
/// # Errors
///
/// Returns one [`Error`] per `{$var}` whose path is not in `values`, naming
/// the full path and anchored to the exact `{$var}` byte range in the source
/// file.
pub fn interpolate<S: std::hash::BuildHasher>(
    description: &Description,
    values: &HashMap<String, String, S>,
) -> Result<RenderedDescription, Vec<Error>> {
    expand(description, values, None)
}

/// Expands the `{$var}` and the `{@id}` references of a description in one
/// pass. `item` answers what the id of a reference names, given the id as
/// it is written.
///
/// # Errors
///
/// Returns one [`Error`] per `{$var}` whose path is not in `values`, and one
/// per `{@id}` that names no item or names a node, each anchored to the
/// exact byte range of the reference in the source file.
pub fn interpolate_with_items<'a, S: std::hash::BuildHasher>(
    description: &Description,
    values: &HashMap<String, String, S>,
    item: &dyn Fn(&str) -> Named<'a>,
) -> Result<RenderedDescription, Vec<Error>> {
    expand(description, values, Some(item))
}

fn expand<'a, S: std::hash::BuildHasher>(
    description: &Description,
    values: &HashMap<String, String, S>,
    item: Option<&dyn Fn(&str) -> Named<'a>>,
) -> Result<RenderedDescription, Vec<Error>> {
    let raw = &description.raw;
    let mut rendered = String::with_capacity(raw.len());
    let mut references = Vec::new();
    let mut places = Vec::new();
    let mut errors = Vec::new();
    let mut position = 0;

    while let Some((marker, sigil)) = next_marker(raw, position, item.is_some()) {
        rendered.push_str(&raw[position..marker]);
        let name_start = marker + 2;

        // `{`, `$`, `@`, and `}` are ASCII, so slicing at these offsets is
        // safe even when the surrounding text is multibyte. Text full of
        // bare `{$` with no `}` rescans to the end each time — quadratic,
        // accepted for hand-authored descriptions.
        let reference = raw[name_start..]
            .find('}')
            .map(|close| (&raw[name_start..name_start + close], name_start + close + 1))
            .filter(|(name, _)| match sigil {
                Sigil::Value => is_value_path(name),
                Sigil::Item => is_item_reference(name),
            });

        let Some((name, end)) = reference else {
            // Not the exact pattern: the marker is ordinary text. Rescanning
            // from just past it still catches a marker later in the skipped
            // range, since a new marker needs a fresh `{`.
            rendered.push_str(&raw[marker..name_start]);
            position = name_start;
            continue;
        };

        let span = Span {
            file_id: description.span.file_id,
            start: description.span.start + marker,
            end: description.span.start + end,
        };
        match (sigil, item) {
            (Sigil::Value, _) => match values.get(name) {
                Some(value) => rendered.push_str(value),
                None => errors.push(Error::new(span, format!("undefined variable `{name}`"))),
            },
            (Sigil::Item, Some(item)) => match item(name) {
                Named::Item { id, name } => {
                    let start = rendered.len();
                    rendered.push_str(name);
                    references.push(id.to_owned());
                    places.push(start..rendered.len());
                }
                Named::Node => errors.push(Error::new(
                    span,
                    format!(
                        "`{name}` is a node, not an item: `{{@id}}` refers to a term, a figure \
                         or a table"
                    ),
                )),
                Named::Nothing => {
                    errors.push(Error::new(span, format!("undefined item `{name}`")));
                }
            },
            (Sigil::Item, None) => unreachable!("no `{{@` is looked for without items"),
        }
        position = end;
    }
    rendered.push_str(&raw[position..]);

    if errors.is_empty() {
        Ok(RenderedDescription {
            rendered,
            references,
            places,
            span: description.span,
        })
    } else {
        Err(errors)
    }
}

/// Which of the two notations a marker opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sigil {
    /// `{$`
    Value,
    /// `{@`
    Item,
}

/// The first `{$` at or after `from`, or, with `items`, the first of `{$`
/// and `{@`: its offset and which it is.
///
/// One scan forward over the `{` of the text: what it passes is not looked
/// at again, so a text with many markers of one kind and none of the other
/// is read once, not once for each marker.
fn next_marker(raw: &str, from: usize, items: bool) -> Option<(usize, Sigil)> {
    let bytes = raw.as_bytes();
    let mut at = from;
    while let Some(found) = raw[at..].find('{') {
        let open = at + found;
        match bytes.get(open + 1) {
            Some(b'$') => return Some((open, Sigil::Value)),
            Some(b'@') if items => return Some((open, Sigil::Item)),
            _ => at = open + 1,
        }
    }
    None
}

/// Every `{@id}` of `raw`, the text of a description or of the body of an
/// item, in the order they are written: the byte range of the id between
/// `{@` and `}`, and the id as written.
///
/// It reads the text as [`interpolate_with_items`] does and resolves
/// nothing: what is not exactly a reference is passed over, and so is a
/// `{$var}`. For a caller that has to say where in the source each reference
/// stands — an editor that jumps from one, lists them, or renames their item.
#[must_use]
pub fn item_references(raw: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut position = 0;
    while let Some((marker, sigil)) = next_marker(raw, position, true) {
        let start = marker + 2;
        let exact = raw[start..]
            .find('}')
            .map(|close| start..start + close)
            .filter(|range| match sigil {
                Sigil::Value => is_value_path(&raw[range.clone()]),
                Sigil::Item => is_item_reference(&raw[range.clone()]),
            });
        match exact {
            Some(range) => {
                position = range.end + 1;
                if sigil == Sigil::Item {
                    found.push((range.clone(), &raw[range]));
                }
            }
            None => position = start,
        }
    }
    found
}

/// Whether `path` is one or more `.`-joined names, the grammar inside `{$...}`.
fn is_value_path(path: &str) -> bool {
    path.split('.').all(is_variable_name)
}

/// Whether `reference` is an id as a list writes one, the grammar inside
/// `{@...}`: identifiers joined by `::`, with or without a leading `::`.
fn is_item_reference(reference: &str) -> bool {
    reference
        .strip_prefix("::")
        .unwrap_or(reference)
        .split("::")
        .all(is_variable_name)
}

/// Whether `name` matches the identifier grammar `[A-Za-z_][A-Za-z0-9_-]*`,
/// shared with values-file key validation so every defined key is referenceable.
pub(crate) fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceMap;

    /// Builds a description whose fence content starts at byte `start` of a
    /// synthetic file, mirroring how the parser fills in `Description`.
    fn description(raw: &str, start: usize) -> Description {
        let mut map = SourceMap::new();
        let file_id = map.add_file("test.inka".into(), format!("{}{raw}", " ".repeat(start)));
        Description {
            raw: raw.to_string(),
            info: None,
            fence_length: 3,
            span: Span {
                file_id,
                start,
                end: start + raw.len(),
            },
        }
    }

    fn values(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn expands_defined_variables() {
        // Arrange
        let description = description("uses {$scheme} and {$_curve}", 0);
        let values = values(&[("scheme", "sshsig"), ("_curve", "ed25519")]);

        // Act
        let rendered = interpolate(&description, &values).expect("defined variables expand");

        // Assert
        assert_eq!(rendered.rendered(), "uses sshsig and ed25519");
        assert_eq!(rendered.span(), description.span);
    }

    #[test]
    fn expands_hyphenated_variable_names() {
        // Arrange: identifiers allow `-` after the first character.
        let description = description("orbit: {$orbit-altitude}", 0);
        let values = values(&[("orbit-altitude", "500 km")]);

        // Act
        let rendered = interpolate(&description, &values).expect("hyphenated name expands");

        // Assert
        assert_eq!(rendered.rendered(), "orbit: 500 km");
    }

    #[test]
    fn expands_dotted_paths() {
        // Arrange
        let description = description("d = {$instrument.diameter_cm} cm", 0);
        let values = values(&[("instrument.diameter_cm", "30")]);

        // Act
        let rendered = interpolate(&description, &values).expect("dotted path expands");

        // Assert
        assert_eq!(rendered.rendered(), "d = 30 cm");
    }

    #[test]
    fn reports_an_undefined_path_by_its_full_spelling() {
        // Arrange: the table exists, the leaf under it does not.
        let description = description("{$instrument.missing}", 0);
        let values = values(&[("instrument", "{ mass = 1 }")]);

        // Act
        let errors = interpolate(&description, &values).expect_err("missing leaf is an error");

        // Assert
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].message, "undefined variable `instrument.missing`");
        let span = errors[0].span.expect("interpolation errors are anchored");
        assert_eq!((span.start, span.end), (0, "{$instrument.missing}".len()));
    }

    #[test]
    fn leaves_malformed_paths_literal() {
        // Arrange
        let description = description("{$a.} {$.a} {$a..b} {$a.1b} {$a::b}", 0);
        let values = values(&[("a", "x")]);

        // Act
        let rendered =
            interpolate(&description, &values).expect("malformed paths are plain text, not errors");

        // Assert
        assert_eq!(rendered.rendered(), "{$a.} {$.a} {$a..b} {$a.1b} {$a::b}");
    }

    #[test]
    fn reports_undefined_variable_with_source_span() {
        // Arrange: `{$missing}` occupies bytes 4..14 of the raw text.
        let description = description("see {$missing}!", 100);

        // Act
        let errors = interpolate(&description, &HashMap::new())
            .expect_err("undefined variable should be an error");

        // Assert
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].message, "undefined variable `missing`");
        let span = errors[0].span.expect("interpolation errors are anchored");
        assert_eq!(span.start, 104);
        assert_eq!(span.end, 114);
    }

    #[test]
    fn reports_every_undefined_variable() {
        // Arrange
        let description = description("{$a} {$b}", 0);

        // Act
        let errors = interpolate(&description, &HashMap::new())
            .expect_err("undefined variables should be errors");

        // Assert
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].message, "undefined variable `a`");
        assert_eq!(errors[1].message, "undefined variable `b`");
    }

    #[test]
    fn locates_undefined_variable_after_multibyte_text_by_byte_offset() {
        // Arrange: "日本語 " is 10 bytes, so `{$v}` occupies bytes 10..14.
        let description = description("日本語 {$v}", 7);

        // Act
        let errors = interpolate(&description, &HashMap::new())
            .expect_err("undefined variable should be an error");

        // Assert
        let span = errors[0].span.expect("interpolation errors are anchored");
        assert_eq!(span.start, 17);
        assert_eq!(span.end, 21);
    }

    #[test]
    fn leaves_inexact_patterns_literal() {
        // Arrange
        let description = description("{$} {$1a} {$a b} {$tail", 0);

        // Act
        let rendered = interpolate(&description, &HashMap::new())
            .expect("inexact patterns are plain text, not errors");

        // Assert
        assert_eq!(rendered.rendered(), "{$} {$1a} {$a b} {$tail");
    }

    #[test]
    fn expands_marker_that_follows_an_inexact_pattern() {
        // Arrange: the scan must resume inside the skipped `{$1a}` range.
        let description = description("{$1a{$x}", 0);
        let values = values(&[("x", "1")]);

        // Act
        let rendered = interpolate(&description, &values).expect("second marker expands");

        // Assert
        assert_eq!(rendered.rendered(), "{$1a1");
    }

    #[test]
    fn does_not_reexpand_expanded_values() {
        // Arrange
        let description = description("{$x}", 0);
        let values = values(&[("x", "{$y}"), ("y", "z")]);

        // Act
        let rendered = interpolate(&description, &values).expect("single pass expands");

        // Assert
        assert_eq!(rendered.rendered(), "{$y}");
    }

    // --- `{@id}` ---------------------------------------------------------

    /// The items `rw` ("reaction wheel") and `aocs::layout` ("Figure 1"),
    /// and the node `leaf`, as a reference written at the root finds them.
    fn item(reference: &str) -> Named<'static> {
        match reference {
            "rw" | "::rw" => Named::Item {
                id: "rw",
                name: "reaction wheel",
            },
            "aocs::layout" | "::aocs::layout" => Named::Item {
                id: "aocs::layout",
                name: "Figure 1",
            },
            "odd" => Named::Item {
                id: "odd",
                name: "{$scheme} {@rw}",
            },
            "leaf" => Named::Node,
            _ => Named::Nothing,
        }
    }

    #[test]
    fn expands_a_reference_to_the_display_name_of_its_item() {
        // Arrange
        let description = description("Each {@rw} in {@aocs::layout}, see {@::rw}", 0);

        // Act
        let rendered = interpolate_with_items(&description, &values(&[]), &item)
            .expect("the references name items");

        // Assert
        assert_eq!(
            rendered.rendered(),
            "Each reaction wheel in Figure 1, see reaction wheel"
        );
        assert_eq!(rendered.references(), ["rw", "aocs::layout", "rw"]);
    }

    #[test]
    fn notes_where_the_display_name_of_each_reference_stands() {
        // Arrange: a value before the references moves them, and a display
        // name is written as text beside one.
        let description = description("{$scheme}: reaction wheel, {@rw} in {@aocs::layout}", 0);
        let values = values(&[("scheme", "sshsig")]);

        // Act
        let rendered =
            interpolate_with_items(&description, &values, &item).expect("both are defined");

        // Assert: one place for each reference, in their order, each the
        // run the expansion wrote and no other run that reads the same.
        let text = rendered.rendered();
        let places = rendered.reference_places();
        assert_eq!(places.len(), rendered.references().len());
        assert_eq!(places[0], 24..38);
        assert_eq!(&text[places[0].clone()], "reaction wheel");
        assert_eq!(&text[places[1].clone()], "Figure 1");
    }

    #[test]
    fn expands_values_and_references_in_one_pass() {
        // Arrange
        let description = description("{$scheme}: {@rw}, {$scheme}", 0);
        let values = values(&[("scheme", "sshsig")]);

        // Act
        let rendered =
            interpolate_with_items(&description, &values, &item).expect("both are defined");

        // Assert
        assert_eq!(rendered.rendered(), "sshsig: reaction wheel, sshsig");
        assert_eq!(rendered.references(), ["rw"]);
    }

    #[test]
    fn a_reference_inside_a_value_is_literal() {
        // Arrange
        let description = description("{$note}", 0);
        let values = values(&[("note", "see {@rw} and {@missing}")]);

        // Act
        let rendered =
            interpolate_with_items(&description, &values, &item).expect("the value is defined");

        // Assert: the value is not scanned again, so it names no item.
        assert_eq!(rendered.rendered(), "see {@rw} and {@missing}");
        assert_eq!(rendered.references(), Vec::<String>::new());
    }

    #[test]
    fn a_value_or_a_reference_inside_a_display_name_is_literal() {
        // Arrange
        let description = description("{@odd}", 0);
        let values = values(&[("scheme", "sshsig")]);

        // Act
        let rendered =
            interpolate_with_items(&description, &values, &item).expect("the item is defined");

        // Assert
        assert_eq!(rendered.rendered(), "{$scheme} {@rw}");
        assert_eq!(rendered.references(), ["odd"]);
    }

    #[test]
    fn what_is_not_exactly_a_reference_is_literal() {
        // Arrange
        let raw = "{@} {@ rw} {@rw } {@rw::} {@::} {@1a} {@a.b} {@rw {@rw} @rw {rw} {@unclosed";
        let description = description(raw, 0);

        // Act
        let rendered =
            interpolate_with_items(&description, &values(&[]), &item).expect("nothing to report");

        // Assert: only the one exact `{@rw}` expands.
        assert_eq!(
            rendered.rendered(),
            "{@} {@ rw} {@rw } {@rw::} {@::} {@1a} {@a.b} {@rw reaction wheel @rw {rw} {@unclosed"
        );
        assert_eq!(rendered.references(), ["rw"]);
    }

    #[test]
    fn reports_a_reference_that_names_no_item_at_its_place() {
        // Arrange
        let description = description("see {@missing} and {@rw}", 10);

        // Act
        let errors = interpolate_with_items(&description, &values(&[]), &item)
            .expect_err("`missing` names nothing");

        // Assert
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].message, "undefined item `missing`");
        let span = errors[0].span.expect("the error has a place");
        assert_eq!((span.start, span.end), (14, 24));
    }

    #[test]
    fn reports_a_reference_that_names_a_node() {
        // Arrange
        let description = description("see {@leaf}", 0);

        // Act
        let errors = interpolate_with_items(&description, &values(&[]), &item)
            .expect_err("`leaf` is a node");

        // Assert
        assert_eq!(
            errors[0].message,
            "`leaf` is a node, not an item: `{@id}` refers to a term, a figure or a table"
        );
        let span = errors[0].span.expect("the error has a place");
        assert_eq!((span.start, span.end), (4, 11));
    }

    #[test]
    fn reports_undefined_values_and_items_together() {
        // Arrange
        let description = description("{@missing} {$missing}", 0);

        // Act
        let errors = interpolate_with_items(&description, &values(&[]), &item)
            .expect_err("neither is defined");

        // Assert
        let messages: Vec<&str> = errors.iter().map(|error| error.message.as_str()).collect();
        assert_eq!(
            messages,
            ["undefined item `missing`", "undefined variable `missing`"]
        );
    }

    #[test]
    fn without_items_a_reference_stays_as_written() {
        // Arrange
        let description = description("{@rw} uses {$scheme}", 0);
        let values = values(&[("scheme", "sshsig")]);

        // Act
        let rendered = interpolate(&description, &values).expect("the value is defined");

        // Assert
        assert_eq!(rendered.rendered(), "{@rw} uses sshsig");
        assert_eq!(rendered.references(), Vec::<String>::new());
    }

    #[test]
    fn the_next_marker_is_the_first_of_either_kind_from_where_the_scan_stands() {
        // Arrange
        let raw = "a { b {x} {@i} {$v} {@j}";

        // Act & Assert: with items, each marker in turn; without, a `{@`
        // is passed over as any other `{`.
        assert_eq!(next_marker(raw, 0, true), Some((10, Sigil::Item)));
        assert_eq!(next_marker(raw, 11, true), Some((15, Sigil::Value)));
        assert_eq!(next_marker(raw, 16, true), Some((20, Sigil::Item)));
        assert_eq!(next_marker(raw, 21, true), None);
        assert_eq!(next_marker(raw, 0, false), Some((15, Sigil::Value)));
        assert_eq!(next_marker(raw, 16, false), None);
        assert_eq!(next_marker("ends with {", 0, true), None);
    }

    #[test]
    fn a_text_of_many_references_of_one_kind_is_read_in_one_pass() {
        // Arrange: 200,000 values and no reference to an item, then the
        // same number of references and no value. Looking for the other
        // marker through the rest of the text at each one would read some
        // 10^11 bytes for each; one pass reads a megabyte.
        const COUNT: usize = 200_000;
        let of_values = description(&"{$v} ".repeat(COUNT), 0);
        let of_items = description(&"{@rw} ".repeat(COUNT), 0);
        let values = values(&[("v", "x")]);
        let started = std::time::Instant::now();

        // Act
        let with_values =
            interpolate_with_items(&of_values, &values, &item).expect("the value is defined");
        let with_items =
            interpolate_with_items(&of_items, &values, &item).expect("the item is defined");

        // Assert
        assert_eq!(with_values.rendered().len(), COUNT * 2);
        assert_eq!(with_items.references().len(), COUNT);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn the_references_of_a_text_are_found_where_they_are_written() {
        // Arrange: a reference, a value, what is not exactly a reference,
        // a qualified reference and one from the root.
        let raw = "A {@rw} of {$mass}, {@ no}, {$a{@aocs::rw}} and {@::top}.";

        // Act
        let found = item_references(raw);

        // Assert: the ids as written, each at its place between `{@` and `}`.
        let ids: Vec<&str> = found.iter().map(|(_, id)| *id).collect();
        assert_eq!(ids, ["rw", "aocs::rw", "::top"]);
        for (range, id) in &found {
            assert_eq!(&raw[range.clone()], *id);
            assert_eq!(&raw[range.start - 2..range.start], "{@");
            assert_eq!(&raw[range.end..=range.end], "}");
        }
    }

    #[test]
    fn the_references_found_are_the_ones_interpolation_expands() {
        // Arrange
        let raw = "{@rw} {$v} {@aocs::layout}{@rw} {@} {@c";
        let description = description(raw, 0);
        let values = values(&[("v", "{@hidden}")]);

        // Act
        let rendered = interpolate_with_items(&description, &values, &item)
            .expect("every reference names an item");
        let found: Vec<&str> = item_references(raw).into_iter().map(|(_, id)| id).collect();

        // Assert: one for one, in order; the `{@hidden}` of the value is in
        // neither.
        assert_eq!(found, rendered.references());
        assert_eq!(found, ["rw", "aocs::layout", "rw"]);
    }
}

//! What an SVG must not hold to be the image of a figure: anything that
//! could run script, and anything that reaches outside the file.
//!
//! A front end shows a figure only as an image element, where a browser
//! runs no script and loads nothing else, so this is a second line: the
//! file is also what a reader may open on its own.
//!
//! The file is read as XML, and what does not parse is refused. A document
//! type declaration is refused too: it can define entities, which hide what
//! the file holds from a reading of its text, and it may name a file
//! outside.

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// Why the SVG `bytes` may not be shown, as words that follow "the SVG of
/// the figure": empty when it may. Each kind of finding is said once, with
/// the first place it is found.
pub(super) fn findings(bytes: &[u8]) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return vec!["is not UTF-8 text".to_owned()];
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let document = match roxmltree::Document::parse(text) {
        Ok(document) => document,
        Err(roxmltree::Error::DtdDetected) => {
            return vec![
                "has a document type declaration (`<!DOCTYPE`), which can define entities and \
                 name a file outside; remove it"
                    .to_owned(),
            ];
        }
        Err(error) => return vec![format!("does not parse as XML ({error})")],
    };
    let root = document.root_element();
    if root.tag_name().name() != "svg" || root.tag_name().namespace() != Some(SVG_NAMESPACE) {
        return vec![format!(
            "does not have an `svg` element of the namespace `{SVG_NAMESPACE}` as its root"
        )];
    }

    let mut found = Findings::default();
    for node in document.descendants() {
        if let Some(instruction) = node.pi() {
            if instruction.target.eq_ignore_ascii_case("xml-stylesheet") {
                found.add(
                    "stylesheet",
                    "refers outside the file with an `xml-stylesheet` processing instruction"
                        .to_owned(),
                );
            }
            continue;
        }
        if !node.is_element() {
            continue;
        }
        let element = node.tag_name().name();
        if element.eq_ignore_ascii_case("script") {
            found.add("script", "contains a `script` element".to_owned());
        }
        if element.eq_ignore_ascii_case("foreignObject") {
            found.add(
                "foreignObject",
                "contains a `foreignObject` element".to_owned(),
            );
        }
        if element.eq_ignore_ascii_case("style") {
            let sheet: String = node
                .descendants()
                .filter_map(|inner| inner.text())
                .collect();
            if let Some(reach) = css_reach(&sheet, true) {
                found.add("css", format!("{reach} in a `style` element"));
            }
        }
        for attribute in node.attributes() {
            let name = attribute.name();
            let lower = name.to_ascii_lowercase();
            let value = attribute.value();
            if lower.starts_with("on") {
                found.add("event", format!("has an `on*` attribute, `{name}`"));
            }
            if matches!(lower.as_str(), "href" | "src") && !is_local(value) {
                found.add(
                    "reference",
                    format!(
                        "refers outside the file with `{name}=\"{}\"`",
                        shortened(value)
                    ),
                );
            }
            if lower == "base" && attribute.namespace() == Some(XML_NAMESPACE) {
                found.add(
                    "base",
                    "has an `xml:base` attribute, which moves every reference outside the file"
                        .to_owned(),
                );
            }
            // An animation that sets a reference writes it where the checks
            // above do not see it. The attribute is told by its local name,
            // whatever prefix it is written with: a prefix may be bound to
            // any namespace, and no attribute called `href` or `src` is
            // animated for another reason.
            let animated = value.trim().to_ascii_lowercase();
            let local = animated.rsplit(':').next().unwrap_or(&animated);
            if lower == "attributename" && matches!(local, "href" | "src") {
                found.add(
                    "animated",
                    format!("animates the reference `{}`", value.trim()),
                );
            }
            // A presentation attribute holds a CSS value, and so may any
            // other: `fill="url(...)"`.
            let style = lower == "style";
            if (style || value.contains('('))
                && let Some(reach) = css_reach(value, style)
            {
                found.add("css", format!("{reach} in the attribute `{name}`"));
            }
        }
    }
    found.messages
}

/// The findings so far, one for each kind.
#[derive(Default)]
struct Findings {
    kinds: Vec<&'static str>,
    messages: Vec<String>,
}

impl Findings {
    fn add(&mut self, kind: &'static str, message: String) {
        if !self.kinds.contains(&kind) {
            self.kinds.push(kind);
            self.messages.push(message);
        }
    }
}

/// Whether `target`, the value of a reference, stays in the file: empty, a
/// fragment of the document (`#id`), or data written in place (`data:`).
fn is_local(target: &str) -> bool {
    let target = target.trim();
    target.is_empty()
        || target.starts_with('#')
        || target
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
}

/// How the CSS `text` reaches outside the file, as words that follow "the
/// SVG of the figure", or `None` when it does not: a `url(...)` that is not
/// local, a function that takes a URL as a bare string, a CSS escape, which
/// can spell any of these unseen, and, in a sheet (`sheet`), an `@import`.
fn css_reach(text: &str, sheet: bool) -> Option<String> {
    if text.contains('\\') {
        return Some("has a CSS escape (`\\`), which can hide a reference,".to_owned());
    }
    let lower = text.to_ascii_lowercase();
    if sheet && lower.contains("@import") {
        return Some("imports a style sheet with `@import`".to_owned());
    }
    for function in ["image-set(", "src("] {
        if lower.contains(function) {
            return Some(format!(
                "uses `{function}...)`, which can refer outside the file,"
            ));
        }
    }
    let mut rest = lower.as_str();
    while let Some(found) = rest.find("url(") {
        let after = &rest[found + 4..];
        let end = after.find(')').unwrap_or(after.len());
        let target = after[..end].trim().trim_matches(['"', '\'']);
        if !is_local(target) {
            return Some(format!(
                "refers outside the file with `url({})`",
                shortened(target)
            ));
        }
        rest = &after[end..];
    }
    None
}

/// `value`, cut to what a message can carry.
fn shortened(value: &str) -> String {
    const LIMIT: usize = 60;
    if value.chars().count() <= LIMIT {
        value.to_owned()
    } else {
        let cut: String = value.chars().take(LIMIT).collect();
        format!("{cut}…")
    }
}

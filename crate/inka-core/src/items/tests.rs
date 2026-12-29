use super::svg::findings;

const NS: &str = "xmlns=\"http://www.w3.org/2000/svg\"";

/// The findings of an SVG whose root element holds `inner`.
fn of(inner: &str) -> Vec<String> {
    findings(format!("<svg {NS}>{inner}</svg>").as_bytes())
}

#[test]
fn an_svg_that_stays_in_its_file_has_no_finding() {
    // Arrange: fragments of the document, data written in place, a style
    // sheet without a reference, and a path whose name begins with `on`.
    let svg = format!(
        "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- drawn by hand -->\n\
         <svg {NS} xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 10 10\">\
         <style>.a {{ fill: url(#g); stroke: red }}</style>\
         <defs><linearGradient id=\"g\"/><path id=\"one\" d=\"M0 0L1 1\"/></defs>\
         <use xlink:href=\"#one\"/><use href=\" #one \"/>\
         <rect fill=\"url( '#g' )\" style=\"filter: url(#f)\" transform=\"rotate(45)\"/>\
         <image href=\"data:image/png;base64,iVBORw0KGgo=\"/>\
         <a href=\"\"><text>on\\off</text></a>\
         </svg>"
    );

    // Act
    let found = findings(svg.as_bytes());

    // Assert
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn a_script_element_is_found_in_any_namespace_and_any_case() {
    assert_eq!(of("<g><script/></g>"), ["contains a `script` element"]);
    assert_eq!(
        of("<SCRIPT xmlns=\"http://www.w3.org/1999/xhtml\"/>"),
        ["contains a `script` element"]
    );
}

#[test]
fn an_event_attribute_is_found_on_any_element() {
    assert_eq!(
        of("<g><rect OnClick=\"x()\"/></g>"),
        ["has an `on*` attribute, `OnClick`"]
    );
    assert_eq!(
        of("<animate onbegin=\"x()\"/>"),
        ["has an `on*` attribute, `onbegin`"]
    );
}

#[test]
fn a_foreign_object_is_found() {
    assert_eq!(
        of("<foreignObject width=\"1\"/>"),
        ["contains a `foreignObject` element"]
    );
}

#[test]
fn a_reference_to_another_file_is_found_wherever_it_is_written() {
    let xlink = "xmlns:xlink=\"http://www.w3.org/1999/xlink\"";
    for (inner, expected) in [
        (
            "<use href=\"other.svg#a\"/>".to_owned(),
            "refers outside the file with `href=\"other.svg#a\"`",
        ),
        (
            format!("<image {xlink} xlink:href=\"//example.com/a.png\"/>"),
            "refers outside the file with `href=\"//example.com/a.png\"`",
        ),
        (
            "<a href=\"javascript:alert(1)\"/>".to_owned(),
            "refers outside the file with `href=\"javascript:alert(1)\"`",
        ),
        (
            "<iframe xmlns=\"http://www.w3.org/1999/xhtml\" src=\"https://example.com\"/>"
                .to_owned(),
            "refers outside the file with `src=\"https://example.com\"`",
        ),
        (
            "<rect fill=\"url(https://example.com/p.svg#a)\"/>".to_owned(),
            "refers outside the file with `url(https://example.com/p.svg#a)` in the attribute \
             `fill`",
        ),
        (
            "<rect style=\"fill: URL( 'a.svg#p' )\"/>".to_owned(),
            "refers outside the file with `url(a.svg#p)` in the attribute `style`",
        ),
        (
            "<style>@font-face { src: url(\"https://example.com/f.woff\") }</style>".to_owned(),
            "refers outside the file with `url(https://example.com/f.woff)` in a `style` element",
        ),
        (
            "<style><![CDATA[@import 'a.css';]]></style>".to_owned(),
            "imports a style sheet with `@import` in a `style` element",
        ),
        (
            "<style>.a { fill: u\\72l(a.svg#p) }</style>".to_owned(),
            "has a CSS escape (`\\`), which can hide a reference, in a `style` element",
        ),
        (
            "<rect style=\"background: image-set('a.png' 1x)\"/>".to_owned(),
            "uses `image-set(...)`, which can refer outside the file, in the attribute `style`",
        ),
        (
            "<g xml:base=\"https://example.com/\"/>".to_owned(),
            "has an `xml:base` attribute, which moves every reference outside the file",
        ),
        (
            "<set attributeName=\"href\" to=\"#a\"/>".to_owned(),
            "animates the reference `href`",
        ),
        (
            "<set xmlns:a=\"http://www.w3.org/1999/xlink\" attributeName=\"a:href\" \
             to=\"https://example.com/a.svg\"/>"
                .to_owned(),
            "animates the reference `a:href`",
        ),
        (
            "<animate attributeName=\" XLINK:HREF \" values=\"#a;#b\"/>".to_owned(),
            "animates the reference `XLINK:HREF`",
        ),
    ] {
        assert_eq!(of(&inner), [expected], "{inner}");
    }
}

#[test]
fn a_style_sheet_named_by_a_processing_instruction_is_found() {
    // Act
    let found = findings(
        format!("<?xml-stylesheet href=\"a.css\" type=\"text/css\"?><svg {NS}/>").as_bytes(),
    );

    // Assert
    assert_eq!(
        found,
        ["refers outside the file with an `xml-stylesheet` processing instruction"]
    );
}

#[test]
fn a_document_type_declaration_is_refused() {
    // Act: the declaration names a file outside, and can define an entity
    // that spells what the checks look for.
    let found = findings(
        format!(
            "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \
             \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\"><svg {NS}/>"
        )
        .as_bytes(),
    );

    // Assert
    assert_eq!(
        found,
        [
            "has a document type declaration (`<!DOCTYPE`), which can define entities and name a \
          file outside; remove it"
        ]
    );
}

#[test]
fn what_is_not_an_svg_document_is_refused() {
    let broken = findings(b"<svg");
    assert!(
        matches!(broken.as_slice(), [only] if only.starts_with("does not parse as XML (")),
        "{broken:?}"
    );
    assert_eq!(findings(b"\xff\xfe<\0s\0"), ["is not UTF-8 text"]);
    assert_eq!(
        findings(b"<html xmlns=\"http://www.w3.org/1999/xhtml\"/>"),
        [
            "does not have an `svg` element of the namespace `http://www.w3.org/2000/svg` as its \
          root"
        ]
    );
    assert_eq!(
        findings(b"<svg/>"),
        [
            "does not have an `svg` element of the namespace `http://www.w3.org/2000/svg` as its \
          root"
        ]
    );
}

#[test]
fn bytes_are_an_image_a_figure_shows_only_when_a_project_could_load_them_as_one() {
    use super::image::{ImageType, MAX_IMAGE_BYTES, shown_as};

    // Arrange
    let png = b"\x89PNG\r\n\x1a\nrest";
    let svg = format!("<svg {NS}><rect/></svg>");
    let scripted = format!("<svg {NS}><script/></svg>");
    let large = [png.as_slice(), &vec![0; MAX_IMAGE_BYTES]].concat();

    // Act & Assert: the name and the content agree, in any case of the
    // extension, and an SVG carries nothing a figure refuses.
    assert_eq!(shown_as("layout.PNG", png), Some(ImageType::Png));
    assert_eq!(shown_as("layout.svg", svg.as_bytes()), Some(ImageType::Svg));
    assert_eq!(shown_as("layout.svg", png), None);
    assert_eq!(shown_as("layout.png", svg.as_bytes()), None);
    assert_eq!(shown_as("layout.svg", scripted.as_bytes()), None);
    assert_eq!(shown_as("layout.txt", png), None);
    assert_eq!(shown_as("layout.png", &large), None);
}

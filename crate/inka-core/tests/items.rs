//! Terms, figures and tables through a loaded project: the blocks, the
//! `{@id}` references, and what `inka check` finds about them.

use std::fs;
use std::path::Path;

use inka_core::argument::load_argument;
use inka_core::ast::ItemKind;
use inka_core::graph::{self, Graph};
use inka_core::items::{ImageType, Items, MAX_IMAGE_BYTES};
use inka_core::project::{LoadError, Project, load_project};
use inka_core::source::{SourceMap, Span};

const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = [\"values.toml\"]\n";
const VALUES: &str = "margin = \"30 %\"\nnote = \"see {@rw}\"\n";

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F'];
const WEBP: &[u8] = b"RIFF\x1a\0\0\0WEBPVP8 ";
const SVG: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>";

/// A project directory with the manifest, the values and `files`, each by
/// its path from the project root.
fn project(files: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest is written");
    fs::write(dir.path().join("values.toml"), VALUES).expect("the values are written");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
    for (path, content) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is created");
        fs::write(path, content).expect("the file is written");
    }
    dir
}

/// A project whose argument is the one file `argument/a.inka`.
fn argument(text: &str) -> tempfile::TempDir {
    project(&[("argument/a.inka", text.as_bytes())])
}

/// An objective `root` over the fiat `leaf`, whose description is `text`.
fn rooted(text: &str) -> String {
    format!(
        "objective root {{\n```\nThe claim\n```\nsupporters: leaf\n}}\n\nfiat leaf {{\n```\n{text}\n```\n}}\n"
    )
}

fn term(id: &str, name: &str, body: &str) -> String {
    format!("\nterm {id} {{\n```\n{body}\n```\nname: \"{name}\"\n}}\n")
}

fn figure(id: &str, file: &str) -> String {
    format!(
        "\nfigure {id} {{\n```\nThe caption\n```\nname: \"Figure {id}\"\nfile: \"{file}\"\n}}\n"
    )
}

fn loaded(dir: &Path) -> Project {
    load_project(dir).result.expect("the project loads")
}

/// `file:line:column: message` for a finding at `span`, lines and columns
/// from 1, the file by its name.
fn located(source_map: &SourceMap, span: Option<Span>, message: &str) -> String {
    let Some(span) = span else {
        return message.to_owned();
    };
    let file = source_map.file(span.file_id).expect("the file is known");
    let (line, column) = file.line_col(span.start);
    let name = file.path.file_name().expect("a file has a name");
    format!(
        "{}:{}:{}: {message}",
        name.to_string_lossy(),
        line + 1,
        column + 1
    )
}

/// The errors a project that does not load is refused for, each at its place.
fn load_errors(dir: &Path) -> Vec<String> {
    match load_project(dir).result {
        Err(LoadError::Invalid { source_map, errors }) => errors
            .iter()
            .map(|error| located(&source_map, error.span, &error.message))
            .collect(),
        Ok(_) => panic!("the project loads"),
        Err(other) => panic!("the project is refused for something else: {other}"),
    }
}

/// The errors of a project with the one figure `f`, whose file is `file`.
fn figure_errors(file: &str, files: &[(&str, &[u8])]) -> Vec<String> {
    let text = rooted("See {@f}") + &figure("f", file);
    let mut all = vec![("argument/a.inka", text.as_bytes())];
    all.extend_from_slice(files);
    let dir = project(&all);
    load_errors(dir.path())
        .into_iter()
        .map(|error| {
            error
                .strip_prefix("a.inka:19:7: ")
                .unwrap_or_else(|| panic!("the error is not at the file of the figure: {error}"))
                .to_owned()
        })
        .collect()
}

/// The errors of a project whose one figure is the SVG `svg`.
fn svg_errors(svg: &str) -> Vec<String> {
    figure_errors("f.svg", &[("f.svg", svg.as_bytes())])
}

fn description_of<'p>(project: &'p Project, id: &str) -> &'p str {
    project
        .blocks
        .iter()
        .find(|block| block.common().id.value == id)
        .expect("the block is defined")
        .common()
        .description
        .rendered()
}

// --- Blocks ----------------------------------------------------------------

#[test]
fn a_project_loads_its_terms_figures_and_tables_beside_its_blocks() {
    // Arrange
    let text = rooted("Each {@rw} in {@layout} keeps {@budget}")
        + "\n// A wheel.\nterm rw #aocs {\n```\nA flywheel.\n```\nname: \"reaction wheel\"\n}\n"
        + &figure("layout", "figures/layout.png")
        + "\ntable budget {\n```\n| wheel | margin |\n```\nname: \"the budget\"\n}\n";
    let dir = project(&[
        ("argument/a.inka", text.as_bytes()),
        ("figures/layout.png", PNG),
    ]);

    // Act
    let project = loaded(dir.path());

    // Assert
    let kinds: Vec<(&str, &str)> = project
        .items
        .iter()
        .map(|item| (item.kind.keyword(), item.id.value.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [("term", "rw"), ("figure", "layout"), ("table", "budget")]
    );
    let rw = &project.items[0];
    assert_eq!(rw.name.value, "reaction wheel");
    assert_eq!(rw.tags[0].value, "aocs");
    assert_eq!(rw.comment.as_ref().expect("a comment").text(), "A wheel.");
    assert_eq!(rw.body.rendered(), "A flywheel.\n");
    assert!(
        matches!(&project.items[1].kind, ItemKind::Figure(file) if file.path.value == "figures/layout.png")
    );
    let image = &project.images["layout"];
    assert_eq!(image.kind, ImageType::Png);
    assert_eq!(&*image.bytes, PNG);
}

#[test]
fn an_item_is_no_node_of_the_argument() {
    // Arrange
    let dir = argument(&(rooted("Each {@rw}") + &term("rw", "reaction wheel", "A flywheel.")));

    // Act
    let project = loaded(dir.path());
    let graph = Graph::build(&project.blocks).expect("the graph builds");
    let argument = load_argument(dir.path()).expect("the argument loads");

    // Assert: not among the blocks, not in the graph, not in the view.
    assert_eq!(project.blocks.len(), 2);
    assert_eq!(graph.len(), 2);
    assert!(graph.node("rw").is_none());
    assert!(argument.view.nodes.iter().all(|node| node.id != "rw"));
    assert_eq!(graph::check(&project).errors, []);
}

#[test]
fn a_list_that_names_an_item_names_no_node() {
    // Arrange: the objective lists the term as a supporter.
    let text = "objective root {\n```\nThe claim {@rw}\n```\nsupporters: rw\n}\n".to_owned()
        + &term("rw", "reaction wheel", "A flywheel.");
    let dir = argument(&text);

    // Act
    let project = loaded(dir.path());
    let errors = graph::check(&project).errors;

    // Assert
    let messages: Vec<&str> = errors.iter().map(|error| error.message.as_str()).collect();
    assert_eq!(messages, ["undefined reference `rw`"]);
}

#[test]
fn an_id_used_by_a_node_and_an_item_is_the_duplicate_id_error() {
    // Arrange
    let dir = argument(&(rooted("A leaf") + &term("leaf", "Leaf", "A leaf.")));

    // Act
    let errors = load_errors(dir.path());

    // Assert: at the later of the two definitions.
    assert_eq!(errors, ["a.inka:14:6: duplicate id `leaf`"]);
}

#[test]
fn an_id_used_by_two_items_is_the_duplicate_id_error() {
    // Arrange
    let text = rooted("Each {@rw}") + &term("rw", "one", "x") + &term("rw", "two", "y");
    let dir = argument(&text);

    // Act
    let errors = load_errors(dir.path());

    // Assert
    assert_eq!(errors, ["a.inka:21:6: duplicate id `rw`"]);
}

#[test]
fn an_item_lies_in_the_namespace_of_its_file() {
    // Arrange: `rw` is defined at the root and in `aocs`.
    let root = rooted("{@rw}, {@aocs::rw}, {@::rw}") + &term("rw", "root wheel", "x");
    let aocs = "fiat inner {\n```\n{@rw}, {@aocs::rw}, {@::rw}\n```\n}\n".to_owned()
        + &term("rw", "aocs wheel", "Not the {@::rw}, and not {@rw} either.");
    let dir = project(&[
        ("argument/a.inka", root.as_bytes()),
        ("argument/aocs/b.inka", aocs.as_bytes()),
    ]);

    // Act: the body of `aocs::rw` refers to itself, which is refused, so
    // the references are read off the error and off a project without it.
    let errors = load_errors(dir.path());
    let aocs = aocs.replace(", and not {@rw} either", "");
    fs::write(dir.path().join("argument/aocs/b.inka"), aocs).expect("the file is written");
    let project = loaded(dir.path());

    // Assert: a plain reference names the item of its own namespace.
    assert_eq!(
        errors,
        ["b.inka:7:6: cycle of references between items: aocs::rw → aocs::rw"]
    );
    assert_eq!(
        description_of(&project, "leaf"),
        "root wheel, aocs wheel, root wheel\n"
    );
    assert_eq!(
        description_of(&project, "aocs::inner"),
        "aocs wheel, aocs wheel, root wheel\n"
    );
    let items = Items::new(&project.items);
    let inner = items.get("aocs::rw").expect("the item is defined");
    assert_eq!(inner.body.rendered(), "Not the root wheel.\n");
    assert_eq!(inner.body.references(), ["rw"]);
}

// --- References --------------------------------------------------------------

#[test]
fn a_reference_expands_to_the_display_name_in_a_description_and_in_a_body() {
    // Arrange
    let text = rooted("Each {@rw} keeps a margin of {$margin}")
        + &term(
            "rw",
            "reaction wheel",
            "Mounted as in {@layout}, with {$margin}.",
        )
        + &term("layout", "the layout", "A pyramid.");
    let dir = argument(&text);

    // Act
    let project = loaded(dir.path());

    // Assert
    assert_eq!(
        description_of(&project, "leaf"),
        "Each reaction wheel keeps a margin of 30 %\n"
    );
    let items = Items::new(&project.items);
    assert_eq!(
        items
            .get("rw")
            .expect("the item is defined")
            .body
            .rendered(),
        "Mounted as in the layout, with 30 %.\n"
    );
}

#[test]
fn a_reference_in_a_comment_is_literal() {
    // Arrange: the comment names an item, and something that is none.
    let text = "// About {@rw} and {@missing}.\n".to_owned()
        + &rooted("Each {@rw}")
        + &term("rw", "reaction wheel", "A flywheel.");
    let dir = argument(&text);

    // Act
    let project = loaded(dir.path());

    // Assert
    let comment = project.blocks[0]
        .common()
        .comment
        .as_ref()
        .expect("the objective has a comment");
    assert_eq!(comment.text(), "About {@rw} and {@missing}.");
}

#[test]
fn a_reference_inside_a_value_is_literal_and_so_is_one_inside_a_display_name() {
    // Arrange: the value `note` is "see {@rw}".
    let text = rooted("{$note}; {@odd}")
        + &term("odd", "{$margin} of {@rw}", "x")
        + &term("rw", "reaction wheel", "{$note}");
    let dir = argument(&text);

    // Act
    let project = loaded(dir.path());

    // Assert: neither is expanded again, and neither is a reference.
    let leaf = project
        .blocks
        .iter()
        .find(|block| block.common().id.value == "leaf")
        .expect("the block is defined");
    let description = &leaf.common().description;
    assert_eq!(description.rendered(), "see {@rw}; {$margin} of {@rw}\n");
    assert_eq!(description.references(), ["odd"]);
    let rw = Items::new(&project.items).get("rw").expect("defined");
    assert_eq!(rw.body.rendered(), "see {@rw}\n");
    assert_eq!(rw.body.references(), Vec::<String>::new());
}

#[test]
fn the_items_a_description_reaches_come_in_the_order_a_walk_meets_them() {
    // Arrange: the description names `b`, `a`, `b`; `b` leads to `d` and
    // `a`, and `a` to `c` and `d`.
    let text = rooted("{@b} {@a} {@b}")
        + &term("a", "A", "{@c} {@d}")
        + &term("b", "B", "{@d} {@a}")
        + &term("c", "C", "x")
        + &term("d", "D", "x")
        + &term("e", "E", "{@a}");
    let dir = argument(&text);

    // Act
    let project = loaded(dir.path());
    let items = Items::new(&project.items);
    let leaf = project
        .blocks
        .iter()
        .find(|block| block.common().id.value == "leaf")
        .expect("the block is defined");
    let reached: Vec<&str> = items
        .reached(&leaf.common().description)
        .iter()
        .map(|item| item.id.value.as_str())
        .collect();

    // Assert: depth first, each item once, `e` not at all.
    assert_eq!(leaf.common().description.references(), ["b", "a", "b"]);
    assert_eq!(reached, ["b", "d", "a", "c"]);
}

// --- Findings ------------------------------------------------------------------

#[test]
fn a_reference_that_names_no_item_is_an_error_at_the_reference() {
    // Arrange
    let text = rooted("Each {@wheel} here") + &term("rw", "reaction wheel", "As {@nothing}.");
    let dir = argument(&text);

    // Act
    let errors = load_errors(dir.path());

    // Assert
    assert_eq!(
        errors,
        [
            "a.inka:10:6: undefined item `wheel`",
            "a.inka:16:4: undefined item `nothing`",
        ]
    );
}

#[test]
fn a_reference_that_names_a_node_is_an_error_at_the_reference() {
    // Arrange
    let dir = argument(&rooted("As {@root} says"));

    // Act
    let errors = load_errors(dir.path());

    // Assert
    assert_eq!(
        errors,
        [
            "a.inka:10:4: `root` is a node, not an item: `{@id}` refers to a term, a figure or a \
          table"
        ]
    );
}

#[test]
fn a_cycle_of_references_between_items_is_an_error_with_its_path() {
    // Arrange: a → b → c → a, and `d` refers to itself.
    let text = rooted("{@a} {@d}")
        + &term("a", "A", "{@b}")
        + &term("b", "B", "{@c}")
        + &term("c", "C", "{@a}")
        + &term("d", "D", "{@d}");
    let dir = argument(&text);

    // Act
    let errors = load_errors(dir.path());

    // Assert: each cycle once, at its first item.
    assert_eq!(
        errors,
        [
            "a.inka:14:6: cycle of references between items: a → b → c → a",
            "a.inka:35:6: cycle of references between items: d → d",
        ]
    );
}

#[test]
fn an_item_nothing_refers_to_is_a_warning_of_the_check() {
    // Arrange: `rw` is used, `layout` only by `rw`, `spare` by nothing.
    let text = rooted("Each {@rw}")
        + &term("rw", "reaction wheel", "As in {@layout}.")
        + &term("layout", "the layout", "A pyramid.")
        + &term("spare", "spare", "Unused.");
    let dir = argument(&text);

    // Act
    let project = loaded(dir.path());
    let found = graph::check(&project);

    // Assert: a warning, so the check passes.
    assert_eq!(found.errors, []);
    let warnings: Vec<String> = found
        .warnings
        .iter()
        .map(|warning| located(&project.source_map, warning.span, &warning.message))
        .collect();
    assert_eq!(
        warnings,
        [
            "a.inka:28:6: term `spare` is not referred to: no description and no item names it \
          with `{@spare}`"
        ]
    );
}

// --- Figures -------------------------------------------------------------------

#[test]
fn a_figure_takes_a_png_a_jpeg_a_webp_and_an_svg() {
    for (file, content, kind) in [
        ("figures/f.png", PNG, ImageType::Png),
        ("figures/f.jpg", JPEG, ImageType::Jpeg),
        ("figures/f.JPEG", JPEG, ImageType::Jpeg),
        ("figures/f.webp", WEBP, ImageType::Webp),
        ("figures/f.svg", SVG.as_bytes(), ImageType::Svg),
    ] {
        // Arrange
        let text = rooted("See {@f}") + &figure("f", file);
        let dir = project(&[("argument/a.inka", text.as_bytes()), (file, content)]);

        // Act
        let project = loaded(dir.path());

        // Assert
        assert_eq!(project.images["f"].kind, kind, "{file}");
        assert_eq!(kind.media_type().split('/').next(), Some("image"));
    }
}

#[test]
fn a_figure_whose_file_is_missing_is_an_error_at_the_file() {
    // Act
    let errors = figure_errors("figures/none.png", &[]);

    // Assert
    assert_eq!(
        errors,
        ["the file of the figure is missing: `figures/none.png`"]
    );
}

#[test]
fn a_figure_whose_caption_does_not_render_is_still_checked_for_its_file() {
    // Arrange: the caption names a value the project does not define, and
    // the file is not there.
    let text = rooted("See {@f}").replace("{@f}", "the figure")
        + "\nfigure f {\n```\nOf {$no_such_value}\n```\nname: \"F\"\nfile: \"none.png\"\n}\n";
    let dir = argument(&text);

    // Act
    let errors = load_errors(dir.path());

    // Assert: both are said.
    assert_eq!(
        errors,
        [
            "a.inka:16:4: undefined variable `no_such_value`",
            "a.inka:19:7: the file of the figure is missing: `none.png`",
        ]
    );
}

#[test]
fn a_figure_whose_file_is_a_directory_is_an_error() {
    // Act: a file lies under the path the figure names.
    let errors = figure_errors("f.png", &[("f.png/inner.png", PNG)]);

    // Assert
    assert_eq!(
        errors,
        ["the file of the figure cannot be read: `f.png`: Is a directory"]
    );
}

#[test]
fn a_figure_whose_file_lies_outside_the_project_is_an_error() {
    for file in ["../f.png", "figures/../../f.png", "/etc/f.png"] {
        // Act
        let errors = figure_errors(file, &[]);

        // Assert
        assert_eq!(
            errors,
            [format!(
                "the file of the figure lies outside the project: `{file}`; name a file under \
                 the project root by its path from there"
            )]
        );
    }
}

#[cfg(unix)]
#[test]
fn a_figure_whose_file_is_a_link_out_of_the_project_is_an_error() {
    // Arrange: `figures/f.png` leads to a file beside the project.
    let outside = tempfile::tempdir().expect("a temporary directory");
    fs::write(outside.path().join("f.png"), PNG).expect("the image is written");
    let text = rooted("See {@f}") + &figure("f", "figures/f.png");
    let dir = project(&[("argument/a.inka", text.as_bytes())]);
    fs::create_dir(dir.path().join("figures")).expect("the directory is created");
    std::os::unix::fs::symlink(
        outside.path().join("f.png"),
        dir.path().join("figures/f.png"),
    )
    .expect("the link is made");

    // Act
    let errors = load_errors(dir.path());

    // Assert
    assert_eq!(
        errors,
        [
            "a.inka:19:7: the file of the figure lies outside the project: `figures/f.png`; name a \
          file under the project root by its path from there"
        ]
    );
}

#[test]
fn a_figure_whose_file_stays_in_the_project_through_a_parent_is_read() {
    // Arrange
    let text = rooted("See {@f}") + &figure("f", "figures/../f.png");
    let dir = project(&[("argument/a.inka", text.as_bytes()), ("f.png", PNG)]);

    // Act
    let project = loaded(dir.path());

    // Assert
    assert_eq!(project.images["f"].kind, ImageType::Png);
}

#[test]
fn a_figure_of_another_type_by_its_name_is_an_error() {
    // Act
    let errors = figure_errors("f.gif", &[("f.gif", b"GIF89a")]);

    // Assert
    assert_eq!(
        errors,
        [
            "the file of the figure is not a PNG, JPEG, SVG or WebP image by its name: `f.gif`; \
          the extension is `.png`, `.jpg`, `.jpeg`, `.svg` or `.webp`"
        ]
    );
}

#[test]
fn a_figure_whose_name_and_first_bytes_disagree_is_an_error() {
    // Act
    let jpeg_as_png = figure_errors("f.png", &[("f.png", JPEG)]);
    let svg_as_webp = figure_errors("f.webp", &[("f.webp", SVG.as_bytes())]);

    // Assert
    assert_eq!(
        jpeg_as_png,
        [
            "the file of the figure is named as a PNG image and its content is a JPEG image: \
          `f.png`"
        ]
    );
    assert_eq!(
        svg_as_webp,
        [
            "the file of the figure is named as a WebP image and its content is a SVG image: \
          `f.webp`"
        ]
    );
}

#[test]
fn a_figure_whose_first_bytes_are_of_no_image_is_an_error() {
    // Act
    let errors = figure_errors("f.png", &[("f.png", b"GIF89a")]);

    // Assert
    assert_eq!(
        errors,
        ["the content of the file of the figure is not a PNG, JPEG, SVG or WebP image: `f.png`"]
    );
}

#[test]
fn a_figure_larger_than_five_mebibytes_is_an_error_and_one_of_that_size_is_not() {
    // Arrange
    let mut at_the_limit = PNG.to_vec();
    at_the_limit.resize(MAX_IMAGE_BYTES, 0);
    let mut over = at_the_limit.clone();
    over.push(0);

    // Act
    let accepted = {
        let text = rooted("See {@f}") + &figure("f", "f.png");
        let dir = project(&[
            ("argument/a.inka", text.as_bytes()),
            ("f.png", &at_the_limit),
        ]);
        load_project(dir.path()).result.is_ok()
    };
    let errors = figure_errors("f.png", &[("f.png", &over)]);

    // Assert
    assert_eq!(MAX_IMAGE_BYTES, 5 * 1024 * 1024);
    assert!(accepted, "a file of exactly 5 MiB is taken");
    assert_eq!(
        errors,
        ["the file of the figure is larger than 5 MiB: `f.png`"]
    );
}

/// A reader of the disk that notes the most it was asked for of the file
/// of a figure, and refuses to read one whole.
struct Bounded {
    asked: std::cell::Cell<usize>,
}

impl inka_core::storage::ReadText for Bounded {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        assert!(
            path.extension().is_none_or(|extension| extension != "png"),
            "the file of a figure is not read whole: {}",
            path.display()
        );
        inka_core::storage::DiskText.read(path)
    }

    fn read_up_to(&self, path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
        self.asked.set(limit);
        inka_core::storage::DiskText.read_up_to(path, limit)
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        inka_core::storage::DiskText.list(dir)
    }
}

#[test]
fn no_more_of_the_file_of_a_figure_is_read_than_tells_that_it_is_too_large() {
    // Arrange: a file of three times the limit.
    let mut large = PNG.to_vec();
    large.resize(3 * MAX_IMAGE_BYTES, 0);
    let text = rooted("See {@f}") + &figure("f", "f.png");
    let dir = project(&[("argument/a.inka", text.as_bytes()), ("f.png", &large)]);
    let reader = Bounded {
        asked: std::cell::Cell::new(0),
    };

    // Act
    let result = inka_core::project::load_project_with(dir.path(), &reader).result;
    let read = inka_core::storage::ReadText::read_up_to(
        &inka_core::storage::DiskText,
        &dir.path().join("f.png"),
        MAX_IMAGE_BYTES + 1,
    )
    .expect("the file reads");

    // Assert: one byte past the limit is asked for, and no more is read.
    assert!(
        matches!(&result, Err(LoadError::Invalid { errors, .. })
            if errors[0].message == "the file of the figure is larger than 5 MiB: `f.png`"),
        "{result:?}"
    );
    assert_eq!(reader.asked.get(), MAX_IMAGE_BYTES + 1);
    assert_eq!(read.len(), MAX_IMAGE_BYTES + 1);
}

#[test]
fn an_svg_with_a_script_element_is_an_error() {
    // Act
    let errors =
        svg_errors("<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>");

    // Assert
    assert_eq!(
        errors,
        ["the SVG of the figure contains a `script` element: `f.svg`"]
    );
}

#[test]
fn an_svg_with_an_event_attribute_is_an_error() {
    // Act
    let errors = svg_errors("<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>");

    // Assert
    assert_eq!(
        errors,
        ["the SVG of the figure has an `on*` attribute, `onload`: `f.svg`"]
    );
}

#[test]
fn an_svg_with_a_foreign_object_is_an_error() {
    // Act
    let errors = svg_errors(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><foreignObject><p xmlns=\"http://www.w3.org/1999/xhtml\">x</p></foreignObject></svg>",
    );

    // Assert
    assert_eq!(
        errors,
        ["the SVG of the figure contains a `foreignObject` element: `f.svg`"]
    );
}

#[test]
fn an_svg_that_refers_outside_the_file_is_an_error() {
    // Act
    let errors = svg_errors(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><image href=\"https://example.com/a.png\"/></svg>",
    );

    // Assert
    assert_eq!(
        errors,
        ["the SVG of the figure refers outside the file with \
          `href=\"https://example.com/a.png\"`: `f.svg`"]
    );
}

#[test]
fn an_svg_is_reported_for_everything_it_is_refused_for() {
    // Act
    let errors = svg_errors(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" onclick=\"x()\"><script/><foreignObject/><use href=\"other.svg#a\"/></svg>",
    );

    // Assert
    assert_eq!(
        errors,
        [
            "the SVG of the figure has an `on*` attribute, `onclick`: `f.svg`",
            "the SVG of the figure contains a `script` element: `f.svg`",
            "the SVG of the figure contains a `foreignObject` element: `f.svg`",
            "the SVG of the figure refers outside the file with `href=\"other.svg#a\"`: `f.svg`",
        ]
    );
}

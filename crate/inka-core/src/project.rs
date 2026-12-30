//! Project loading: `inka.toml`, the `argument/` convention, and `{$var}`
//! and `{@id}` expansion, combined into one loaded project — and, over the same files and
//! values, formatting every argument file.
//!
//! The argument is read by convention — every `*.inka` directly under
//! `argument/` — so splitting or renaming files never needs a manifest edit.
//! Subdirectories are rejected rather than skipped: namespace resolution is
//! out of proof-of-concept scope, and silently ignoring files would let the
//! same tree mean something different once namespaces exist.
//!
//! Files are read in sorted path order, but nothing downstream may depend on
//! registration order: graph construction sorts blocks by ID, so file layout
//! and declaration order never change an output.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ast::{Block, Description, Item};
use crate::evidence::{EvidenceError, EvidenceSet, load_files_noting};
use crate::format::format_source;
use crate::interpolate::RenderedDescription;
use crate::items::{self, Image};
use crate::lexer::Lexer;
use crate::manifest::{
    Manifest, ManifestError, PolicySection, VersionMismatch, parse_manifest,
    require_running_version,
};
use crate::parser::{Parse, parse};
use crate::policy::ast::Policy;
use crate::source::{Error, SourceMap, Span, Warning};
use crate::storage::{DiskText, Entry, EntryKind, ReadText};
use crate::values::{ValuesError, load_values};

/// A fully loaded project: validated manifest, interpolated blocks, and the
/// test evidence the manifest imports, plus the source map that resolves
/// block spans.
///
/// Blocks carry [`RenderedDescription`], so the raw pre-interpolation fence
/// text is not representable here: a later pass cannot read it by mistake.
#[derive(Debug, Clone)]
pub struct Project {
    pub manifest: Manifest,
    pub source_map: SourceMap,
    /// Blocks in file order; consumers must not rely on this order.
    pub blocks: Vec<Block<RenderedDescription>>,
    /// The terms, figures and tables in file order, which descriptions refer
    /// to with `{@id}`; consumers must not rely on this order. They are no
    /// nodes: nothing that walks [`Project::blocks`] meets one.
    /// [`crate::items::Items`] finds one by its id, and the items a
    /// description reaches.
    pub items: Vec<Item<RenderedDescription>>,
    /// The image of every figure, by the full id of the figure: read and
    /// checked when the project loaded, so a figure always has one.
    pub images: BTreeMap<String, Image>,
    /// Every test the manifest's `[evidence]` files provide; empty when the
    /// manifest imports none. Loaded here so that a missing or malformed
    /// evidence file is an input error for every command, not only `eval`.
    pub evidence: EvidenceSet,
    /// What the argument files, the policy and the imported evidence were
    /// warned about as they were read: a spelling that still loads but is
    /// on its way out, and a character no surface draws as written
    /// ([`crate::stand_in`]). They are about the
    /// text, not about what the project evaluates to, so they are not among
    /// the warnings of [`LoadOutcome`], which every command prints:
    /// [`crate::graph::check`] reports them.
    pub source_warnings: Vec<Warning>,
    /// The policy of a project that names one, as read; its
    /// phases are in [`Manifest::phases`].
    pub policy: Option<Policy>,
}

/// The outcome of loading a project directory.
///
/// Errors and the artifact are mutually exclusive — that is what the inner
/// `Result` says — while warnings are orthogonal to success and therefore
/// live outside it, exactly once. A caller that only wants the project can
/// take `outcome.result?`; a caller that reports must read `warnings` first
/// so a failed load still surfaces every finding of the run.
#[derive(Debug)]
pub struct LoadOutcome {
    /// Suspicions raised while loading; the project (if any) is well-formed
    /// despite them.
    pub warnings: Vec<Warning>,
    /// The loaded project, or the reason there is none.
    pub result: Result<Project, LoadError>,
}

/// A reason a project directory could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("failed to read {}: {source}", .path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid {}: {source}", .path.display())]
    Manifest {
        path: PathBuf,
        #[source]
        source: ManifestError,
    },
    /// The project names a version of inka other than the running one.
    /// Nothing was computed from it.
    #[error("{}: {source}", .path.display())]
    Version {
        path: PathBuf,
        #[source]
        source: VersionMismatch,
    },
    #[error(transparent)]
    Values(#[from] ValuesError),
    #[error(transparent)]
    Evidence(#[from] EvidenceError),
    #[error("argument directory not found: {}", .path.display())]
    MissingArgumentDir { path: PathBuf },
    #[error("a directory under argument/ is a namespace: its name must be an identifier other than a mode keyword, and it must not be reached twice: {}", .path.display())]
    UnsupportedSubdirectory { path: PathBuf },
    /// Two argument files lead to one file through a link. Each would be
    /// loaded in its own namespace, but a write through one changes the
    /// other, so what was checked before a write is not what is written.
    #[error("an argument file is reached twice through a link: {}", .path.display())]
    AliasedArgumentFile { path: PathBuf },
    /// The sources were readable but their content is broken. Constructed
    /// only from a non-empty error batch: a stage that found no error keeps
    /// loading instead.
    #[error("{}", render_errors(.source_map, .errors))]
    Invalid {
        source_map: SourceMap,
        errors: Vec<Error>,
    },
}

/// Loads the project rooted at `project_dir` (the directory holding
/// `inka.toml`).
///
/// Loading is staged: manifest, then values, then syntax over every argument
/// file, then interpolation over every description and every item body,
/// with the images of the figures. Each stage reports all of
/// its findings before the next runs, so one broken file does not hide
/// problems in another.
///
/// The `result` is a [`LoadError`] when `inka.toml` is missing or invalid,
/// values files fail to load or collide, `argument/` is missing or contains
/// a subdirectory, a file cannot be read, any file has lexer, parser, or
/// interpolation errors, or an item or the image of a figure is refused.
#[must_use]
pub fn load_project(project_dir: &Path) -> LoadOutcome {
    load_project_with(project_dir, &DiskText)
}

/// Loads the project rooted at `project_dir`, reading file contents through
/// `reader` instead of straight from disk.
///
/// This is [`load_project`] with the content source swapped out: an editor
/// passes a reader that serves its open buffers so analysis sees what is on
/// screen, and a command that will write passes the storage it writes
/// through, so the write is conditional on these reads — see [`ReadText`].
#[must_use]
pub fn load_project_with(project_dir: &Path, reader: &dyn ReadText) -> LoadOutcome {
    // No load-stage warning is made at present: the field is where one that
    // is about the project as a whole would go.
    LoadOutcome {
        warnings: Vec::new(),
        result: load(project_dir, reader),
    }
}

/// Why a text written for a block cannot be shown as the block would read.
#[derive(Debug)]
pub enum RenderTextError {
    /// The text names values or items the project does not define: one
    /// message for each, as `inka check` says it.
    Undefined(Vec<String>),
    /// The manifest, the values files or, for a text that refers to an
    /// item, the argument files do not load: what the project would put in
    /// the text is not known.
    Values(LoadError),
}

/// `text`, written as the description of a new block of the project at
/// `project_dir`, in `namespace` (`power::eps`, or empty at the root), as
/// the block would read once it is in the argument: every `{$name}`
/// replaced by the value of the project and every `{@id}` by the display
/// name of its item, and put in the canonical form a local view shows.
///
/// The manifest and the values files are read. The argument files are read
/// only for a text with `{@` in it, and only for what they define: the ids
/// of the blocks and the display names of the items. A file among them
/// that does not parse gives what it does define.
///
/// # Errors
///
/// [`RenderTextError::Undefined`] when the text names a value or an item
/// the project does not define, or refers to a node, and
/// [`RenderTextError::Values`] when the manifest, the values or the
/// argument files do not load.
pub fn render_text(
    project_dir: &Path,
    reader: &dyn ReadText,
    text: &str,
    namespace: &str,
) -> Result<String, RenderTextError> {
    let manifest = load_manifest(project_dir, reader).map_err(RenderTextError::Values)?;
    let values = load_values(project_dir, &manifest.values.files, reader)
        .map_err(|error| RenderTextError::Values(error.into()))?;
    // The text is not in a file: it is given a place of its own, so that
    // what is said of a name is said of it.
    let mut source_map = SourceMap::new();
    let file_id = source_map.add_file(PathBuf::from("(the text written)"), text.to_owned());
    let description = Description {
        raw: text.to_owned(),
        info: None,
        fence_length: 3,
        span: Span {
            file_id,
            start: 0,
            end: text.len(),
        },
    };
    let (mut blocks, mut defined) = (Vec::new(), Vec::new());
    if text.contains("{@") {
        let argument_dir = project_dir.join("argument");
        for path in argument_files(&argument_dir, reader).map_err(RenderTextError::Values)? {
            let content = read_file(&path, reader).map_err(RenderTextError::Values)?;
            let namespace = namespace_of(&argument_dir, &path);
            let mut parsed = lex_and_parse(&mut source_map, path, content);
            for block in &mut parsed.blocks {
                block.qualify(&namespace);
            }
            for item in &mut parsed.items {
                item.qualify(&namespace);
            }
            blocks.extend(parsed.blocks);
            defined.extend(parsed.items);
        }
    }
    let named = items::names(&blocks, &defined);
    match items::render_text(&description, namespace, &values, &named) {
        Ok(rendered) => Ok(crate::normalize::description(rendered.rendered())),
        Err(errors) => Err(RenderTextError::Undefined(
            errors.into_iter().map(|error| error.message).collect(),
        )),
    }
}

/// Reads and validates `inka.toml`, and refuses a project that names another
/// version of inka. Every entry point that computes from a project starts
/// here, so none of them reads a values or argument file for a project this
/// inka must not compute.
fn load_manifest(project_dir: &Path, reader: &dyn ReadText) -> Result<Manifest, LoadError> {
    let manifest_path = project_dir.join("inka.toml");
    let manifest_text = read_file(&manifest_path, reader)?;
    // The version first, on the text: a manifest this inka finds invalid may
    // be valid for the version it names, so its version is what to report.
    if let Err(source) = require_running_version(&manifest_text) {
        return Err(LoadError::Version {
            path: manifest_path,
            source,
        });
    }
    // The path of the policy file is held here, of the project that is
    // loaded, and not of a manifest as an earlier commit holds it.
    parse_manifest(&manifest_text)
        .and_then(|manifest| {
            if let Some(section) = &manifest.policy {
                section.require_one_file_beside_the_records()?;
            }
            Ok(manifest)
        })
        .map_err(|source| LoadError::Manifest {
            path: manifest_path,
            source,
        })
}

/// Reads the policy file `section` names in the project at `project_dir`:
/// its path and its text.
///
/// A path that does not read and is a directory is refused as the manifest
/// naming one ([`ManifestError::PolicyFileIsDirectory`]), with the other
/// paths a policy file is not named by
/// ([`PolicySection::require_one_file_beside_the_records`]). It is a
/// directory when it lists, or when the directory it is in lists it as one:
/// a directory that can be neither opened nor listed is one all the same.
fn read_policy(
    project_dir: &Path,
    section: &PolicySection,
    reader: &dyn ReadText,
) -> Result<(PathBuf, String), LoadError> {
    let path = policy_path(project_dir, section);
    match read_file(&path, reader) {
        Ok(text) => Ok((path, text)),
        // Asked only of a path that does not read as a file.
        Err(_) if is_directory(&path, reader) => Err(LoadError::Manifest {
            path: project_dir.join("inka.toml"),
            source: ManifestError::PolicyFileIsDirectory {
                file: section.file.display().to_string(),
            },
        }),
        Err(error) => Err(error),
    }
}

/// The reason this inka must not compute the project at `project_dir`, when
/// the project names another version.
///
/// For a caller that carries on with a project that does not load — a server
/// that shows the findings until they are fixed — and still has to stop on
/// this one finding, which no edit of the argument fixes. Any other problem
/// with the manifest is `None` here and is reported by loading the project.
#[must_use]
pub fn version_mismatch(project_dir: &Path, reader: &dyn ReadText) -> Option<LoadError> {
    match load_manifest(project_dir, reader) {
        Err(error @ LoadError::Version { .. }) => Some(error),
        _ => None,
    }
}

fn load(project_dir: &Path, reader: &dyn ReadText) -> Result<Project, LoadError> {
    let mut manifest = load_manifest(project_dir, reader)?;
    let values = load_values(project_dir, &manifest.values.files, reader)?;
    let mut source_warnings = Vec::new();
    let evidence = match &manifest.evidence {
        Some(section) => {
            load_files_noting(project_dir, &section.files, reader, &mut source_warnings)?
        }
        None => EvidenceSet::default(),
    };

    let mut source_map = SourceMap::new();
    let mut blocks = Vec::new();
    let mut parsed_items = Vec::new();
    let mut errors = Vec::new();
    // The policy first: its phases are the project's, which the argument's
    // `until:` names.
    let policy = match &manifest.policy {
        Some(section) => {
            let (path, text) = read_policy(project_dir, section, reader)?;
            let file_id = source_map.add_file(path, text.clone());
            source_warnings.extend(crate::stand_in::warnings(file_id, &text));
            let parse = crate::policy::parse(file_id, &text);
            errors.extend(parse.errors);
            match crate::policy::phases(&parse.policy) {
                Ok(phases) => manifest.phases = phases,
                Err(phase_errors) => errors.extend(phase_errors),
            }
            Some(parse.policy)
        }
        None => None,
    };
    let argument_dir = project_dir.join("argument");
    for path in argument_files(&argument_dir, reader)? {
        let text = read_file(&path, reader)?;
        let namespace = namespace_of(&argument_dir, &path);
        let mut parsed = lex_and_parse(&mut source_map, path, text);
        for block in &mut parsed.blocks {
            block.qualify(&namespace);
        }
        for item in &mut parsed.items {
            item.qualify(&namespace);
        }
        blocks.extend(parsed.blocks);
        parsed_items.extend(parsed.items);
        errors.extend(parsed.errors);
        source_warnings.extend(parsed.warnings);
    }
    if !errors.is_empty() {
        return Err(LoadError::Invalid { source_map, errors });
    }

    // One stage for everything the text of the blocks and the items names:
    // the values, the items, and the images of the figures.
    // The image of a figure is read whether or not its caption renders, so
    // that what is wrong with the file is said beside what is wrong with
    // the text.
    let (images, image_errors) = items::load_images(project_dir, reader, &parsed_items);
    let (blocks, items, mut errors) = items::render(blocks, parsed_items, &values);
    errors.extend(items::cycles(&items));
    errors.extend(image_errors);
    if !errors.is_empty() {
        return Err(LoadError::Invalid { source_map, errors });
    }

    Ok(Project {
        manifest,
        source_map,
        blocks,
        items,
        images,
        evidence,
        source_warnings,
        policy,
    })
}

/// The canonical layout of every argument file of a project.
#[derive(Debug)]
pub struct ProjectFormat {
    /// Every argument file as read, which the errors' spans point into.
    pub source_map: SourceMap,
    /// One entry per argument file, in sorted path order.
    pub files: Vec<FormattedFile>,
}

/// One argument file's formatting.
#[derive(Debug)]
pub struct FormattedFile {
    /// The file's path: the project directory joined with `argument/` and
    /// the file name, or, for a policy file, with the file name alone.
    pub path: PathBuf,
    /// The canonical text when it differs from the file, `None` when the
    /// file is already formatted, or the errors that keep it from being
    /// formatted at all.
    pub result: Result<Option<String>, Vec<Error>>,
}

/// Formats every `*.inka` file of the project rooted at `project_dir`, and
/// every policy file in its root, without writing anything.
///
/// The manifest and values are loaded because whether a fence may be
/// re-indented depends on the values interpolated into it. A file that does
/// not parse is reported, never formatted, and does not stop the others.
///
/// # Errors
///
/// Returns a [`LoadError`] when `inka.toml` or a values file is missing or
/// invalid, or when `argument/` or one of its files cannot be read; nothing
/// is formatted then.
pub fn format_project(
    project_dir: &Path,
    reader: &dyn ReadText,
) -> Result<ProjectFormat, LoadError> {
    let manifest = load_manifest(project_dir, reader)?;
    let values = load_values(project_dir, &manifest.values.files, reader)?;

    let mut source_map = SourceMap::new();
    let mut files = Vec::new();
    for path in argument_files(&project_dir.join("argument"), reader)? {
        let text = read_file(&path, reader)?;
        // The map keeps its own copy so errors can be rendered against it.
        let file_id = source_map.add_file(path.clone(), text.clone());
        let result = format_source(file_id, &text, &values)
            .map(|formatted| (formatted != text).then_some(formatted));
        files.push(FormattedFile { path, result });
    }
    // The policy a project names may lie in a directory below the root; it
    // is formatted with the others, once.
    let mut policies = policy_files(project_dir, reader)?;
    let mut named = None;
    if let Some(section) = &manifest.policy {
        let (path, text) = read_policy(project_dir, section, reader)?;
        if !policies.contains(&path) {
            policies.push(path.clone());
        }
        named = Some((path, text));
    }
    for path in policies {
        let text = match &named {
            Some((named, text)) if *named == path => text.clone(),
            _ => read_file(&path, reader)?,
        };
        let file_id = source_map.add_file(path.clone(), text.clone());
        let result = crate::policy::format(file_id, &text)
            .map(|formatted| (formatted != text).then_some(formatted));
        files.push(FormattedFile { path, result });
    }
    Ok(ProjectFormat { source_map, files })
}

/// The policy file `section` names, in the project at `project_dir`, with
/// the separators of the platform: `inka.toml` may write `config/x.inkapolicy`
/// on Windows too, and the path is compared with paths the walk of the root
/// forms.
fn policy_path(project_dir: &Path, section: &PolicySection) -> PathBuf {
    project_dir.join(section.file.components().collect::<PathBuf>())
}

/// Every policy file (`*.inkapolicy`) directly in the project root, sorted
/// by path. No project reads a policy yet, so every such file is formatted
/// and checked by the language server, whatever `inka.toml` says.
///
/// # Errors
///
/// Returns [`LoadError::Read`] when the root cannot be listed, or when the
/// kind of a `*.inkapolicy` entry cannot be found out.
pub fn policy_files(project_dir: &Path, reader: &dyn ReadText) -> Result<Vec<PathBuf>, LoadError> {
    let mut entries = reader.list(project_dir).map_err(|source| LoadError::Read {
        path: project_dir.to_path_buf(),
        source,
    })?;
    entries.sort();
    let mut files = Vec::new();
    for Entry { path, kind } in entries {
        if path.extension().is_none_or(|ext| ext != "inkapolicy") {
            continue;
        }
        match kind {
            EntryKind::File => files.push(path),
            // A policy file whose kind cannot be found out is not passed
            // over: the storage contract says a caller that would have read
            // the entry fails.
            EntryKind::Uninspected(kind) => {
                return Err(LoadError::Read {
                    path,
                    source: std::io::Error::from(kind),
                });
            }
            EntryKind::Directory | EntryKind::Other => {}
        }
    }
    Ok(files)
}

/// Every `*.inka` under `argument/`, in its subdirectories too, sorted by
/// path. A subdirectory is a namespace (`argument/power/x.inka` is in
/// `power`), so its name must be an identifier.
///
/// # Errors
///
/// Returns a [`LoadError`] when `argument_dir` or one of its directories
/// cannot be listed, or holds a directory or file that the project refuses.
pub fn argument_files(
    argument_dir: &Path,
    reader: &dyn ReadText,
) -> Result<Vec<PathBuf>, LoadError> {
    let mut files = Vec::new();
    collect_argument_files(argument_dir, argument_dir, reader, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_argument_files(
    argument_dir: &Path,
    dir: &Path,
    reader: &dyn ReadText,
    files: &mut Vec<PathBuf>,
) -> Result<(), LoadError> {
    collect_under(argument_dir, dir, reader, files, &mut HashSet::new())
}

/// [`collect_argument_files`], with the real paths of every directory it has
/// entered and every argument file it has taken, so that a directory or a
/// file reached a second time — through a link back up, or through two links
/// to the same place — is refused instead of read again: a plain tree has one
/// real path for each directory and each file.
fn collect_under(
    argument_dir: &Path,
    dir: &Path,
    reader: &dyn ReadText,
    files: &mut Vec<PathBuf>,
    entered: &mut HashSet<PathBuf>,
) -> Result<(), LoadError> {
    let real = reader.real_path(dir).map_err(|source| LoadError::Read {
        path: dir.to_path_buf(),
        source,
    })?;
    if !entered.insert(real) {
        return Err(LoadError::UnsupportedSubdirectory {
            path: dir.to_path_buf(),
        });
    }
    // No existence pre-check: listing directly and classifying the error
    // avoids reporting a directory that vanished in between as a plain read
    // failure, and matches how the manifest read is handled.
    let mut entries = match reader.list(dir) {
        Ok(entries) => entries,
        Err(source)
            if dir == argument_dir
                && matches!(
                    source.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
        {
            return Err(LoadError::MissingArgumentDir {
                path: argument_dir.to_path_buf(),
            });
        }
        Err(source) => {
            return Err(LoadError::Read {
                path: dir.to_path_buf(),
                source,
            });
        }
    };
    // Sorted before descending, so which offender an error names never
    // depends on the order the storage lists in.
    entries.sort();
    for Entry { path, kind } in entries {
        match kind {
            EntryKind::Directory => {
                let named = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(is_namespace_name);
                if !named {
                    return Err(LoadError::UnsupportedSubdirectory { path });
                }
                collect_under(argument_dir, &path, reader, files, entered)?;
            }
            // An entry whose kind cannot be found out may be a directory of
            // argument files: it is not passed over.
            EntryKind::Uninspected(kind) => {
                return Err(LoadError::Read {
                    path,
                    source: std::io::Error::from(kind),
                });
            }
            EntryKind::File if path.extension().is_some_and(|ext| ext == "inka") => {
                if path.file_name().and_then(|name| name.to_str()).is_none() {
                    return Err(LoadError::Read {
                        path,
                        source: std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "the name of an argument file must be valid UTF-8",
                        ),
                    });
                }
                let real = reader.real_path(&path).map_err(|source| LoadError::Read {
                    path: path.clone(),
                    source,
                })?;
                if !entered.insert(real) {
                    return Err(LoadError::AliasedArgumentFile { path });
                }
                files.push(path);
            }
            EntryKind::File | EntryKind::Other => {}
        }
    }
    Ok(())
}

/// The namespace of an argument file: its directories under `argument/`,
/// joined by `::`, or empty for a file at the root.
#[must_use]
pub fn namespace_of(argument_dir: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(argument_dir).unwrap_or(path);
    relative
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("::")
}

/// Whether `name` can name a namespace: an identifier that is not a mode
/// keyword, since a reference reads `fiat::x` as the keyword `fiat`.
fn is_namespace_name(name: &str) -> bool {
    is_identifier(name) && !matches!(name, "objective" | "structure" | "bind" | "fiat")
}

/// Whether `name` is an identifier: `[A-Za-z_][A-Za-z0-9_-]*`.
fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Registers one argument file and lexes/parses the map-owned copy of its
/// text, so the file contents are never cloned.
fn lex_and_parse(source_map: &mut SourceMap, path: PathBuf, text: String) -> Parse {
    let file_id = source_map.add_file(path, text);
    let text = &source_map
        .file(file_id)
        .expect("file was just added to the map")
        .text;
    let mut parsed = match Lexer::new(file_id, text).lex() {
        Ok(tokens) => parse(file_id, &tokens),
        Err(lex_error) => Parse {
            blocks: Vec::new(),
            items: Vec::new(),
            comment: None,
            errors: vec![lex_error],
            warnings: Vec::new(),
        },
    };
    // The characters no surface draws as written are warned of where they
    // are written, whatever they are part of.
    parsed
        .warnings
        .extend(crate::stand_in::warnings(file_id, text));
    parsed
}

fn read_file(path: &Path, reader: &dyn ReadText) -> Result<String, LoadError> {
    reader.read_text(path).map_err(|source| LoadError::Read {
        path: path.to_path_buf(),
        source,
    })
}

/// Whether `path`, which did not read as a file, is a directory: it lists,
/// or the listing of the directory it is in gives it as one.
pub(crate) fn is_directory(path: &Path, reader: &dyn ReadText) -> bool {
    reader.list(path).is_ok()
        || path.parent().is_some_and(|parent| {
            reader.list(parent).is_ok_and(|entries| {
                entries
                    .iter()
                    .any(|entry| entry.path == path && entry.kind == EntryKind::Directory)
            })
        })
}

/// Formats errors as `path:line:column: error: message` lines (1-based), the
/// plain-text fallback used when [`LoadError::Invalid`] is displayed as a
/// plain error. Unanchored errors render as `error: message` alone.
fn render_errors(source_map: &SourceMap, errors: &[Error]) -> String {
    let lines: Vec<String> = errors
        .iter()
        .map(|error| {
            let located = error
                .span
                .and_then(|span| source_map.file(span.file_id).map(|file| (file, span)));
            match located {
                Some((file, span)) => {
                    let (line, column) = file.line_col(span.start);
                    format!(
                        "{}:{}:{}: {error}",
                        file.path.display(),
                        line + 1,
                        column + 1,
                    )
                }
                None => error.to_string(),
            }
        })
        .collect();
    lines.join("\n")
}

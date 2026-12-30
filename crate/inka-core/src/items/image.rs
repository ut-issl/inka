//! The image of a figure: where its file is, what it is, and whether it may
//! be shown.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::storage::ReadText;

use super::svg;

/// The largest file a figure may name: 5 MiB.
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// What the file of a figure may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageType {
    Png,
    Jpeg,
    Svg,
    Webp,
}

impl ImageType {
    /// The name of the type, as a message writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Svg => "SVG",
            Self::Webp => "WebP",
        }
    }

    /// The media type a front end serves the image under.
    #[must_use]
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Svg => "image/svg+xml",
            Self::Webp => "image/webp",
        }
    }

    /// The type the extension of `path` names, in any case.
    fn of_extension(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "svg" => Some(Self::Svg),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    /// The type the first bytes of a file tell: the signature of a PNG, a
    /// JPEG or a WebP, or, for an SVG, the `<` an XML document opens with,
    /// after a byte order mark and white space.
    fn of_content(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Self::Png);
        }
        if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            return Some(Self::Jpeg);
        }
        if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
            return Some(Self::Webp);
        }
        let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let first = text.iter().find(|byte| !byte.is_ascii_whitespace())?;
        (*first == b'<').then_some(Self::Svg)
    }
}

/// The image of a figure, read and checked: one a front end may show as an
/// image element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// What the file is, by its name and by its content, which agree.
    pub kind: ImageType,
    /// The bytes of the file.
    pub bytes: Arc<[u8]>,
}

impl Image {
    /// The SHA-256 of the bytes of the file: what the view hash of a node
    /// that reaches the figure holds of the image.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        use sha2::Digest as _;
        sha2::Sha256::digest(&self.bytes).into()
    }
}

/// Reads the image a figure of the project at `project_dir` names as
/// `written`, a path relative to the project root.
///
/// # Errors
///
/// Returns why the file is not an image the figure may show, one message
/// for each finding: several for an SVG that is refused for several things,
/// one otherwise.
pub(super) fn load(
    project_dir: &Path,
    reader: &dyn ReadText,
    written: &str,
) -> Result<Image, Vec<String>> {
    let one = |message: String| vec![message];
    let outside = || {
        one(format!(
            "the file of the figure lies outside the project: `{written}`; name a file under \
             the project root by its path from there"
        ))
    };
    let relative = inside(Path::new(written)).ok_or_else(outside)?;
    let path = project_dir.join(&relative);
    // A link on the way may lead out of the project. Where the path leads
    // nowhere, the read below says so.
    if let (Ok(root), Ok(real)) = (reader.real_path(project_dir), reader.real_path(&path))
        && !real.starts_with(&root)
    {
        return Err(outside());
    }

    let kind = ImageType::of_extension(&relative).ok_or_else(|| {
        one(format!(
            "the file of the figure is not a PNG, JPEG, SVG or WebP image by its name: \
             `{written}`; the extension is `.png`, `.jpg`, `.jpeg`, `.svg` or `.webp`"
        ))
    })?;
    // No more of the file than tells that it is too large is held: a
    // figure may name any file of the project.
    let bytes = reader
        .read_up_to(&path, MAX_IMAGE_BYTES + 1)
        .map_err(|error| {
            // What reading a directory as a file fails with is the
            // platform's and the storage's, and differs from one to
            // another. Whether the path is a directory is asked of the
            // storage, which lists one, and said in words of its own.
            one(if crate::project::is_directory(&path, reader) {
                format!("the file of the figure is a directory: `{written}`")
            } else if error.kind() == io::ErrorKind::NotFound {
                format!("the file of the figure is missing: `{written}`")
            } else {
                format!("the file of the figure cannot be read: `{written}`: {error}")
            })
        })?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(one(format!(
            "the file of the figure is larger than 5 MiB: `{written}`"
        )));
    }
    match ImageType::of_content(&bytes) {
        Some(told) if told == kind => {}
        Some(told) => {
            return Err(one(format!(
                "the file of the figure is named as a {} image and its content is a {} image: \
                 `{written}`",
                kind.name(),
                told.name()
            )));
        }
        None => {
            return Err(one(format!(
                "the content of the file of the figure is not a PNG, JPEG, SVG or WebP image: \
                 `{written}`"
            )));
        }
    }
    if kind == ImageType::Svg {
        let findings = svg::findings(&bytes);
        if !findings.is_empty() {
            return Err(findings
                .into_iter()
                .map(|finding| format!("the SVG of the figure {finding}: `{written}`"))
                .collect());
        }
    }
    Ok(Image {
        kind,
        bytes: bytes.into(),
    })
}

/// What the file named `name` with the content `bytes` is, when a figure
/// may show it: an image of one of the four types by its name and by its
/// content, which agree, of at most [`MAX_IMAGE_BYTES`], and, for an SVG,
/// one that carries nothing a figure refuses. `None` otherwise.
///
/// This is the check of [`load`] on bytes already read, for a front end
/// that serves a file and has to say what it is: what it answers as an
/// image is what a project could have loaded as one.
#[must_use]
pub fn shown_as(name: &str, bytes: &[u8]) -> Option<ImageType> {
    let kind = ImageType::of_extension(Path::new(name))?;
    if bytes.len() > MAX_IMAGE_BYTES || ImageType::of_content(bytes) != Some(kind) {
        return None;
    }
    if kind == ImageType::Svg && !svg::findings(bytes).is_empty() {
        return None;
    }
    Some(kind)
}

/// The path of the file a figure names as `written`, from the project root:
/// with `/` between its names and without `.` or `..`. For a path that
/// [`load`] took; empty for one it refuses as outside the project.
#[must_use]
pub fn project_path(written: &str) -> String {
    inside(Path::new(written))
        .map(|path| {
            path.components()
                .map(|name| name.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

/// `written` with its `.` and `..` resolved by name, when it is a relative
/// path that stays under the directory it starts from: `None` for an
/// absolute path, and for one whose `..` leads above the start.
fn inside(written: &Path) -> Option<PathBuf> {
    let mut resolved = PathBuf::new();
    for component in written.components() {
        match component {
            Component::Normal(name) => resolved.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !resolved.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(resolved)
}

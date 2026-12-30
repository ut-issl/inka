//! The buffers the editor has open, as the content source for analysis.
//!
//! An entry exists exactly while the editor owns the document's content:
//! `didOpen`/`didChange` install the on-screen text, `didClose` hands the
//! file back to the disk. Analysis reads through [`ReadText`], so an open
//! buffer shadows its saved file and everything else falls through to disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use inka_core::storage::{DiskText, Entry, ReadText};

/// Open-document texts keyed by filesystem path.
#[derive(Debug, Default)]
pub struct Overlays {
    texts: HashMap<PathBuf, String>,
}

impl Overlays {
    /// Installs or replaces the editor's text for a document.
    pub fn open(&mut self, path: PathBuf, text: String) {
        self.texts.insert(path, text);
    }

    /// Releases a document back to its on-disk content.
    pub fn close(&mut self, path: &Path) {
        self.texts.remove(path);
    }

    /// Paths of every open document, the set the server keeps publishing
    /// diagnostics for even when they are clean.
    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.texts.keys()
    }
}

impl ReadText for Overlays {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        match self.texts.get(path) {
            Some(text) => Ok(text.clone().into_bytes()),
            None => DiskText.read(path),
        }
    }

    fn read_up_to(&self, path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
        match self.texts.get(path) {
            Some(text) => {
                let mut content = text.clone().into_bytes();
                content.truncate(limit);
                Ok(content)
            }
            None => DiskText.read_up_to(path, limit),
        }
    }

    /// Which files exist is the disk's to say: an unsaved buffer always
    /// shadows a file that already has a path.
    fn list(&self, dir: &Path) -> std::io::Result<Vec<Entry>> {
        DiskText.list(dir)
    }

    /// Where a path leads is the disk's to say too, so that the editor
    /// refuses the directories and files that links reach twice, as the
    /// command line does, and never walks a loop of links.
    fn real_path(&self, path: &Path) -> std::io::Result<PathBuf> {
        DiskText.real_path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_buffer_shadows_the_disk_until_closed() {
        // Arrange
        let temp = tempfile::tempdir().expect("temp dir");
        let path = temp.path().join("a.inka");
        std::fs::write(&path, "disk").expect("write file");
        let mut overlays = Overlays::default();

        // Act & Assert: buffer wins while open, disk returns after close.
        overlays.open(path.clone(), "buffer".to_owned());
        assert_eq!(overlays.read_text(&path).expect("overlaid read"), "buffer");
        overlays.close(&path);
        assert_eq!(overlays.read_text(&path).expect("disk read"), "disk");
    }

    #[test]
    fn a_bounded_read_answers_the_open_buffer_up_to_the_limit_and_the_disk_once_closed() {
        // Arrange: the disk and the buffer hold different text, both longer
        // than the smaller limit.
        let temp = tempfile::tempdir().expect("temp dir");
        let path = temp.path().join("a.inka");
        std::fs::write(&path, "on the disk").expect("write file");
        let mut overlays = Overlays::default();
        overlays.open(path.clone(), "in the buffer".to_owned());

        // Act
        let whole = overlays.read_up_to(&path, 100).expect("the buffer reads");
        let cut = overlays.read_up_to(&path, 6).expect("the buffer reads");
        overlays.close(&path);
        let closed = overlays.read_up_to(&path, 100).expect("the disk reads");
        let closed_cut = overlays.read_up_to(&path, 6).expect("the disk reads");

        // Assert: the buffer while it is open, whole under the limit and cut
        // at it; the bytes on the disk once it is closed, cut alike.
        assert_eq!(whole, b"in the buffer");
        assert_eq!(cut, b"in the");
        assert_eq!(closed, b"on the disk");
        assert_eq!(closed_cut, b"on the");
    }
}

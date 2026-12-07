//! Shared helpers for the CLI integration-test binaries.
//!
//! Two fixture roots are in play: the workspace fixtures (`dogfood`, `aocs`)
//! that every crate shares, and the CLI's own broken fixtures used to exercise
//! diagnostic rendering and exit codes.

use std::path::{Path, PathBuf};

/// Directory of a shared workspace fixture, such as `dogfood` or `aocs`.
#[allow(dead_code)]
pub fn workspace_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// Directory of a CLI-local fixture under `tests/fixtures/`.
// Each test binary compiles this module separately, and not every binary
// exercises both fixture roots.
#[allow(dead_code)]
pub fn local_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Rendered output with the path separators of the machine written as `/`,
/// so that one snapshot holds on every operating system: on Windows a
/// diagnostic names `.\argument\main.inka`. For output whose only backslashes
/// are path separators.
#[allow(dead_code)]
pub fn with_forward_slashes(output: &str) -> String {
    output.replace('\\', "/")
}

/// Expected output written with `/`, in the path separators of the machine:
/// the commands that list paths print them as the operating system writes
/// them, `.\argument\leaf.inka` on Windows. For expected text whose only
/// slashes are path separators.
#[allow(dead_code)]
pub fn with_native_separators(expected: &str) -> String {
    expected.replace('/', std::path::MAIN_SEPARATOR_STR)
}

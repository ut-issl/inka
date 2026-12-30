//! `inka review --sign-holds` signs with the certificate on the device, and
//! with nothing else: without a valid one, or under another name, nothing is
//! written and the reason is said.
//!
//! The holds it offers and what it writes are tested on a scripted terminal
//! in `review::sign`; a process run here has no terminal.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;

mod common;
use common::{device, valid_device};

/// `inka`, with the configuration directory `config`.
fn inka(config: &Path) -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    command.env("INKA_CONFIG_DIR", config);
    command
}

/// A configuration directory with nothing in it.
fn no_device() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"))
}

/// A project whose `leaf` is held by sato, unsigned.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir creates");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"sign\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    fs::write(
        dir.path().join("argument/arg.inka"),
        "objective root {\n  ```\n  the root claim\n  ```\n  supporters: leaf\n}\n\n\
         fiat leaf {\n  ```\n  taken as given\n  ```\n}\n",
    )
    .expect("the argument writes");
    inka(no_device())
        .args(["review", "--path"])
        .arg(dir.path())
        .args([
            "--as",
            "sato",
            "leaf",
            "--hold",
            "--comment",
            "not given yet",
        ])
        .assert()
        .success();
    dir
}

/// Every file of the store with its bytes.
fn store(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut directories = vec![dir.join("records")];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                directories.push(path);
            } else {
                let content = fs::read(&path).expect("the file reads");
                files.push((path, content));
            }
        }
    }
    files.sort();
    files
}

#[test]
fn without_a_certificate_it_is_an_error_and_nothing_is_written() {
    let dir = project();
    let before = store(dir.path());

    inka(no_device())
        .args(["review", "--sign-holds", "--path"])
        .arg(dir.path())
        .assert()
        .code(1)
        .stdout("")
        .stderr(
            "error: --sign-holds signs with the certificate on this device, and there is none; \
             nothing is written; `inka auth` gets a certificate\n",
        );
    // With --as as well: a name alone signs nothing.
    inka(no_device())
        .args(["review", "--sign-holds", "--as", "sato", "--path"])
        .arg(dir.path())
        .assert()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains(
            "and there is none; nothing is written",
        ));

    assert_eq!(store(dir.path()), before);
}

#[test]
fn a_certificate_that_cannot_sign_is_an_error_with_the_reason() {
    let dir = project();
    let before = store(dir.path());
    // Valid only up to the start of 1970.
    let expired = device("iwata", 0, 1);

    inka(expired.path())
        .args(["review", "--sign-holds", "--path"])
        .arg(dir.path())
        .assert()
        .code(1)
        .stdout("")
        .stderr(
            predicate::str::starts_with(
                "error: --sign-holds signs with the certificate on this device, and it cannot \
                 sign: ",
            )
            .and(predicate::str::ends_with(
                "; nothing is written; `inka auth` gets a certificate\n",
            )),
        );

    assert_eq!(store(dir.path()), before);
}

#[test]
fn as_with_another_name_than_the_certificate_is_refused() {
    let dir = project();
    let before = store(dir.path());
    let config = valid_device("iwata");

    inka(config.path())
        .args(["review", "--sign-holds", "--as", "sato", "--path"])
        .arg(dir.path())
        .assert()
        .code(1)
        .stdout("")
        .stderr(
            "error: the certificate on this device is for `iwata`; `--as sato` cannot record \
             under another name\n",
        );

    assert_eq!(store(dir.path()), before);
}

#[test]
fn with_a_valid_certificate_it_asks_on_a_terminal_only() {
    let dir = project();
    let before = store(dir.path());
    let config = valid_device("iwata");

    // `--as` may repeat the certificate's name, in any case.
    for args in [
        &["review", "--sign-holds"][..],
        &["review", "--sign-holds", "--as", "IWATA"],
    ] {
        inka(config.path())
            .args(args)
            .arg("--path")
            .arg(dir.path())
            .write_stdin("g\n")
            .assert()
            .code(1)
            .stdout("")
            .stderr(predicate::str::contains(
                "standard input is not a terminal; --sign-holds asks about each hold, and signs \
                 one only when it is chosen",
            ));
    }

    assert_eq!(store(dir.path()), before);
}

#[test]
fn it_goes_with_no_other_form_of_the_command() {
    let dir = project();
    let config = valid_device("iwata");
    for rest in [
        &["--list"][..],
        &["--all"],
        &["--tag", "power"],
        &["leaf", "--accept"],
        &["--release", "sha256:00000000"],
        &["--comment", "why"],
    ] {
        inka(config.path())
            .args(["review", "--sign-holds", "--path"])
            .arg(dir.path())
            .args(rest)
            .assert()
            .code(2);
    }
}

#[test]
fn the_help_names_the_mode() {
    inka(no_device())
        .args(["review", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--sign-holds"));
}

#[test]
fn another_name_given_with_an_escape_is_refused_with_the_escape_as_a_code_point() {
    let dir = project();
    let before = store(dir.path());
    let config = valid_device("iwata");

    inka(config.path())
        .args(["review", "--sign-holds", "--as", "sa\u{1b}[2Jto", "--path"])
        .arg(dir.path())
        .assert()
        .code(1)
        .stdout("")
        .stderr(
            "error: the certificate on this device is for `iwata`; `--as sa<U+001B>[2Jto` cannot \
             record under another name\n",
        );

    assert_eq!(store(dir.path()), before);
}

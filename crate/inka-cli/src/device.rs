//! The key and the certificate on this device, and who a session records as.
//!
//! The key is `device_ed25519`, an OpenSSH private key without a
//! passphrase, and its certificate is `device_ed25519-cert.pub`, an OpenSSH
//! certificate line, both in inka's configuration directory
//! ([`config_dir`]). `inka auth` puts them there, and renews the
//! certificate (`crate::auth`); this module only reads them.
//!
//! A session that has a valid certificate signs every record it writes, as
//! the certificate's reviewer. One that has a certificate it cannot use is
//! told why, and records unsigned under `--as`; one with no certificate at
//! all records unsigned under `--as` and is told nothing.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use inka_core::identity::{Device, Issuers};
use inka_core::record::node::same_name;
use ssh_key::{Certificate, PrivateKey};

/// The variable that names inka's configuration directory instead of the
/// platform's.
pub const CONFIG_DIR_VAR: &str = "INKA_CONFIG_DIR";

/// The file of the device key in the configuration directory.
pub const KEY_FILE: &str = "device_ed25519";

/// The file of the certificate of the device key.
pub const CERTIFICATE_FILE: &str = "device_ed25519-cert.pub";

/// inka's configuration directory: the one [`CONFIG_DIR_VAR`] names, or
/// else `inka` in the platform's directory for configuration —
/// `$XDG_CONFIG_HOME` or `~/.config` on Linux and other Unix systems,
/// `~/Library/Application Support` on macOS, `%APPDATA%` on Windows.
/// `None` when none can be told.
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    config_dir_from(&|name| std::env::var_os(name), std::env::home_dir())
}

/// [`config_dir`] with the environment read through `var` and the home
/// directory given.
fn config_dir_from(
    var: &dyn Fn(&str) -> Option<OsString>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    let set = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = set(CONFIG_DIR_VAR) {
        return Some(dir);
    }
    let base = if cfg!(windows) {
        set("APPDATA")
    } else if cfg!(target_os = "macos") {
        home.map(|home| home.join("Library").join("Application Support"))
    } else {
        // The XDG base directory specification ignores a relative path.
        set("XDG_CONFIG_HOME")
            .filter(|dir| dir.is_absolute())
            .or_else(|| home.map(|home| home.join(".config")))
    };
    base.map(|base| base.join("inka"))
}

/// What is on this device to sign with.
#[derive(Debug)]
pub enum Found {
    /// No certificate.
    Nothing,
    /// A key and a certificate that sign now.
    Valid(Box<Device>),
    /// A certificate that cannot be used, and why.
    Unusable(String),
}

/// What is in `dir` to sign with at `now` (Unix seconds), verified under
/// `issuers`.
#[must_use]
pub fn find(dir: &Path, issuers: &Issuers, now: u64) -> Found {
    let certificate_path = dir.join(CERTIFICATE_FILE);
    let certificate = match std::fs::read_to_string(&certificate_path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Found::Nothing,
        Err(error) => return Found::Unusable(unreadable(&certificate_path, &error)),
    };
    let certificate = match Certificate::from_openssh(certificate.trim()) {
        Ok(certificate) => certificate,
        Err(error) => {
            return Found::Unusable(format!(
                "{} is not an OpenSSH certificate: {error}",
                certificate_path.display()
            ));
        }
    };
    let key_path = dir.join(KEY_FILE);
    if let Some(reason) = exposed(&key_path) {
        return Found::Unusable(reason);
    }
    let key = match std::fs::read_to_string(&key_path) {
        Ok(text) => text,
        Err(error) => return Found::Unusable(unreadable(&key_path, &error)),
    };
    let key = match PrivateKey::from_openssh(&key) {
        Ok(key) => key,
        Err(error) => {
            return Found::Unusable(format!(
                "{} is not an OpenSSH private key: {error}",
                key_path.display()
            ));
        }
    };
    match Device::new(key, certificate, issuers, now) {
        Ok(device) => Found::Valid(Box::new(device)),
        Err(error) => Found::Unusable(error.to_string()),
    }
}

/// Why the private key at `path` is not used when others than its owner
/// can read or change it, as ssh refuses such a key; `None` when only its
/// owner can, or when that cannot be told. Windows is not checked.
#[cfg(unix)]
pub(crate) fn exposed(path: &Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode();
    (mode & 0o077 != 0).then(|| {
        format!(
            "{} can be read or changed by others than its owner; `chmod 600` it",
            path.display()
        )
    })
}

#[cfg(not(unix))]
pub(crate) fn exposed(_path: &Path) -> Option<String> {
    None
}

fn unreadable(path: &Path, error: &io::Error) -> String {
    format!("{} cannot be read: {error}", path.display())
}

/// Who a session records as, and what it signs with.
#[derive(Debug, Clone)]
pub struct Identity {
    /// The reviewer: the certificate's when there is a device to sign with,
    /// `--as` otherwise.
    pub approver: String,
    /// The device every record is signed with, or `None` for unsigned
    /// records.
    pub device: Option<Device>,
}

/// What a session that was given `given` with `--as` records as, with
/// `found` on the device.
///
/// A valid certificate decides the reviewer: `--as` may only repeat its
/// name. A certificate that cannot be used is warned of in `warnings`, and
/// the session records unsigned under `--as`, as one with no certificate
/// does; without `--as`, the warning says `without_as` of what follows.
///
/// `Ok(None)` when there is no reviewer: no `--as` and no valid
/// certificate.
///
/// # Errors
///
/// Returns the message of the error when `--as` names another reviewer
/// than the certificate.
pub fn identity(
    given: Option<&str>,
    found: Found,
    without_as: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Identity>, String> {
    let device = match found {
        Found::Valid(device) => device,
        Found::Nothing => return Ok(given.map(unsigned)),
        Found::Unusable(reason) => {
            let then = if given.is_some() {
                "records are written unsigned, under --as"
            } else {
                without_as
            };
            warnings.push(format!(
                "warning: the certificate on this device cannot sign: {reason}; {then}; \
                 `inka auth` gets a new certificate"
            ));
            return Ok(given.map(unsigned));
        }
    };
    let reviewer = device.signer().reviewer().to_owned();
    let device = *device;
    if let Some(given) = given
        && !same_name(given, &reviewer)
    {
        return Err(format!(
            "the certificate on this device is for `{reviewer}`; `--as {given}` cannot record \
             under another name"
        ));
    }
    Ok(Some(Identity {
        approver: reviewer,
        device: Some(device),
    }))
}

fn unsigned(approver: &str) -> Identity {
    Identity {
        approver: approver.to_owned(),
        device: None,
    }
}

/// Whether a certificate file is in [`config_dir`], valid or not.
#[must_use]
pub fn certificate_on_this_device() -> bool {
    config_dir().is_some_and(|dir| dir.join(CERTIFICATE_FILE).exists())
}

/// What this device has to sign with now: the certificate in
/// [`config_dir`], held against the issuer keys inka ships and the clock.
#[must_use]
pub fn on_this_device() -> Found {
    let Some(dir) = config_dir() else {
        return Found::Nothing;
    };
    let now = u64::try_from(jiff::Timestamp::now().as_second()).unwrap_or(0);
    find(&dir, Issuers::shipped(), now)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn dir_with(vars: &[(&str, &str)], home: Option<&str>) -> Option<PathBuf> {
        let vars: HashMap<String, OsString> = vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), OsString::from(value)))
            .collect();
        config_dir_from(&|name| vars.get(name).cloned(), home.map(PathBuf::from))
    }

    #[test]
    fn the_variable_names_the_configuration_directory_itself() {
        assert_eq!(
            dir_with(&[(CONFIG_DIR_VAR, "/tmp/inka-config")], Some("/home/u")),
            Some(PathBuf::from("/tmp/inka-config"))
        );
        // An empty one is as if unset.
        assert_ne!(
            dir_with(&[(CONFIG_DIR_VAR, "")], Some("/home/u")),
            Some(PathBuf::new())
        );
    }

    /// A configuration directory with a device key of the test issuer and
    /// its certificate for `iwata`, valid at any time, the key readable by
    /// its owner only.
    fn configured() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let key = inka_core::identity::test_issuer::device_key(6);
        let certificate = inka_core::identity::test_issuer::Grant {
            reviewer: "iwata",
            provider: inka_core::identity::Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: 0,
            valid_before: u64::MAX,
        }
        .issue(
            key.public_key(),
            &inka_core::identity::test_issuer::current(),
        );
        let key_file = dir.path().join(KEY_FILE);
        std::fs::write(
            &key_file,
            key.to_openssh(ssh_key::LineEnding::LF)
                .expect("the key writes")
                .as_bytes(),
        )
        .expect("the key file writes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600))
                .expect("the permissions change");
        }
        std::fs::write(
            dir.path().join(CERTIFICATE_FILE),
            certificate.to_openssh().expect("the certificate writes"),
        )
        .expect("the certificate file writes");
        dir
    }

    /// Why what is in `dir` cannot be used.
    fn unusable(dir: &Path) -> String {
        match find(dir, Issuers::shipped(), 1_000) {
            Found::Unusable(reason) => reason,
            other => panic!("expected a certificate that cannot be used, got {other:?}"),
        }
    }

    #[test]
    fn a_valid_key_and_certificate_are_found_and_no_certificate_is_nothing() {
        let dir = configured();
        assert!(matches!(
            find(dir.path(), Issuers::shipped(), 1_000),
            Found::Valid(_)
        ));
        let empty = tempfile::tempdir().expect("a temporary directory");
        assert!(matches!(
            find(empty.path(), Issuers::shipped(), 1_000),
            Found::Nothing
        ));
    }

    #[test]
    fn a_certificate_or_a_key_that_does_not_read_or_is_not_there_cannot_be_used() {
        // A certificate that is not one.
        let dir = configured();
        let certificate = dir.path().join(CERTIFICATE_FILE);
        std::fs::write(&certificate, "ssh-ed25519-cert-v01@openssh.com AAAA\n")
            .expect("the file writes");
        assert!(
            unusable(dir.path()).starts_with(&format!(
                "{} is not an OpenSSH certificate: ",
                certificate.display()
            )),
            "{}",
            unusable(dir.path())
        );

        // A key that is not one.
        let dir = configured();
        let key = dir.path().join(KEY_FILE);
        std::fs::write(&key, "not a key\n").expect("the file writes");
        assert!(
            unusable(dir.path()).starts_with(&format!(
                "{} is not an OpenSSH private key: ",
                key.display()
            )),
            "{}",
            unusable(dir.path())
        );

        // No key beside the certificate.
        let dir = configured();
        let key = dir.path().join(KEY_FILE);
        std::fs::remove_file(&key).expect("the key is removed");
        assert!(
            unusable(dir.path()).starts_with(&format!("{} cannot be read: ", key.display())),
            "{}",
            unusable(dir.path())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_key_others_can_read_or_change_cannot_be_used() {
        use std::os::unix::fs::PermissionsExt;
        for mode in [0o640, 0o604, 0o620, 0o602] {
            let dir = configured();
            let key = dir.path().join(KEY_FILE);
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(mode))
                .expect("the permissions change");
            assert_eq!(
                unusable(dir.path()),
                format!(
                    "{} can be read or changed by others than its owner; `chmod 600` it",
                    key.display()
                ),
                "{mode:o}"
            );
        }
    }

    #[test]
    fn an_unusable_certificate_is_warned_of_and_as_records_unsigned() {
        let mut warnings = Vec::new();
        let given = identity(
            Some("sato"),
            Found::Unusable("why".to_owned()),
            "the server is read-only",
            &mut warnings,
        )
        .expect("no error")
        .expect("a reviewer");
        assert_eq!(given.approver, "sato");
        assert!(given.device.is_none());
        assert_eq!(
            warnings,
            [
                "warning: the certificate on this device cannot sign: why; records are written \
              unsigned, under --as; `inka auth` gets a new certificate"
            ]
        );

        // Without --as, the caller says what follows.
        let mut warnings = Vec::new();
        let none = identity(
            None,
            Found::Unusable("why".to_owned()),
            "the server is read-only",
            &mut warnings,
        )
        .expect("no error");
        assert!(none.is_none());
        assert_eq!(
            warnings,
            [
                "warning: the certificate on this device cannot sign: why; the server is \
              read-only; `inka auth` gets a new certificate"
            ]
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn on_linux_it_is_inka_under_the_xdg_configuration_directory() {
        assert_eq!(
            dir_with(&[], Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/inka"))
        );
        assert_eq!(
            dir_with(&[("XDG_CONFIG_HOME", "/xdg")], Some("/home/u")),
            Some(PathBuf::from("/xdg/inka"))
        );
        // A relative one is ignored, as the specification says.
        assert_eq!(
            dir_with(&[("XDG_CONFIG_HOME", "xdg")], Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/inka"))
        );
        assert_eq!(dir_with(&[], None), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn on_macos_it_is_inka_under_application_support() {
        assert_eq!(
            dir_with(&[("XDG_CONFIG_HOME", "/xdg")], Some("/Users/u")),
            Some(PathBuf::from("/Users/u/Library/Application Support/inka"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_it_is_inka_under_appdata() {
        assert_eq!(
            dir_with(&[("APPDATA", r"C:\Users\u\AppData\Roaming")], None),
            Some(PathBuf::from(r"C:\Users\u\AppData\Roaming\inka"))
        );
    }
}

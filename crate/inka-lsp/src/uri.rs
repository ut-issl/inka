//! `file://` URI ↔ filesystem path conversion.
//!
//! lsp-types 0.97 carries a generic RFC 3986 [`Uri`]; mapping the `file`
//! scheme (RFC 8089) onto paths is the server's business. Only absolute
//! `file` URIs are accepted — that is what editors send for local
//! workspaces — and anything else resolves to `None`, which callers treat as
//! "not a document this server analyzes".
//!
//! The mapping is that of the operating system the server runs on:
//!
//! | Path                              | URI                        |
//! | --------------------------------- | -------------------------- |
//! | `/home/user/a.inka` (Unix)        | `file:///home/user/a.inka` |
//! | `C:\dir\a.inka` (Windows)         | `file:///C:/dir/a.inka`    |
//! | `\\host\share\a.inka` (Windows)   | `file://host/share/a.inka` |
//!
//! On Unix a URI with an authority other than `localhost` names another
//! machine and is refused. On Windows such an authority is the host of a UNC
//! path. Reading a URI on Windows also accepts the drive colon
//! percent-encoded (`file:///c%3A/dir/a.inka`, as VS Code writes it) and the
//! UNC host in the path (`file:////host/share/a.inka`); writing one accepts
//! the verbatim forms `\\?\C:\…` and `\\?\UNC\host\share\…` that
//! `std::fs::canonicalize` returns, and names them as the plain path. A UNC
//! host named `localhost` is written in the path
//! (`file:////localhost/share/a.inka`), because as an authority that name
//! means this machine: `file://localhost/C:/dir/a.inka` is `C:\dir\a.inka`.
//!
//! Paths are compared textually throughout the server, so the two directions
//! must round-trip: a path published here and the same path arriving in a
//! later notification have to name the same overlay entry. Both directions
//! therefore normalize nothing beyond percent-coding and, on Windows, the
//! separator: the case of a drive letter is kept as the editor sent it.
//!
//! Knowingly out of scope: non-UTF-8 path bytes resolve to `None` (the
//! project loader works in `String` anyway), and so do the Windows device
//! namespaces (`\\.\…`, `\\?\Volume{…}\…`), which no `file` URI names.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use lsp_types::Uri;

/// Resolves a document URI to the filesystem path it names.
pub fn to_path(uri: &Uri) -> Option<PathBuf> {
    if !uri.scheme()?.as_str().eq_ignore_ascii_case("file") {
        return None;
    }
    let authority = uri.authority().map_or("", |authority| authority.as_str());
    let path = decode(uri.path().as_str())?;
    let text = if cfg!(windows) {
        windows_path(authority, &path)?
    } else {
        unix_path(authority, &path)?
    };
    Some(PathBuf::from(text))
}

/// Builds the `file://` URI naming an absolute path.
///
/// Returns `None` for a relative path or one that is not valid UTF-8: the
/// server only ever publishes about files it resolved from URIs, so neither
/// occurs in practice.
pub fn from_path(path: &Path) -> Option<Uri> {
    if !path.is_absolute() {
        return None;
    }
    let text = path.to_str()?;
    let uri = if cfg!(windows) {
        windows_uri(text)?
    } else {
        unix_uri(text)
    };
    Uri::from_str(&uri).ok()
}

/// RFC 8089: an empty authority and `localhost` both mean this machine.
fn is_this_machine(authority: &str) -> bool {
    authority.is_empty() || authority.eq_ignore_ascii_case("localhost")
}

/// The Unix path a `file` URI names, from its authority and decoded path.
fn unix_path(authority: &str, path: &str) -> Option<String> {
    (is_this_machine(authority) && path.starts_with('/')).then(|| path.to_owned())
}

/// The text of the `file` URI naming an absolute Unix path.
fn unix_uri(path: &str) -> String {
    let mut uri = String::from("file://");
    encode_into(&mut uri, path, false);
    uri
}

/// The Windows path a `file` URI names, from its authority and decoded path.
fn windows_path(authority: &str, path: &str) -> Option<String> {
    if !is_this_machine(authority) {
        // A port or user information has no counterpart in a UNC path.
        if authority.contains([':', '@']) {
            return None;
        }
        return unc_path(&decode(authority)?, path);
    }
    if let Some(unc) = path.strip_prefix("//") {
        // `file:////host/share/…`: the UNC path as a whole in the URI path.
        let share = unc.find('/')?;
        return unc_path(&unc[..share], &unc[share..]);
    }
    let (drive, below) = split_drive(path.strip_prefix('/')?)?;
    if below.is_empty() {
        // `file:///C:` names the root of the drive; `C:` alone is relative.
        return Some(format!("{drive}\\"));
    }
    below
        .starts_with('/')
        .then(|| format!("{drive}{}", below.replace('/', "\\")))
}

/// The UNC path of `host` and a decoded URI path that starts at the share.
fn unc_path(host: &str, path: &str) -> Option<String> {
    let share = path.strip_prefix('/')?.split('/').next()?;
    if share.is_empty() || !is_unc_host(host) {
        return None;
    }
    Some(format!("\\\\{host}{}", path.replace('/', "\\")))
}

/// Whether `host` can be the server of a UNC path. `.` and `?` in its place
/// select the device namespaces instead.
fn is_unc_host(host: &str) -> bool {
    !host.is_empty() && !host.contains(['/', '\\']) && !matches!(host, "." | "?")
}

/// The text of the `file` URI naming an absolute Windows path.
fn windows_uri(path: &str) -> Option<String> {
    const SEPARATORS: [char; 2] = ['\\', '/'];
    let (unc, rest) = if let Some(verbatim) = path.strip_prefix(r"\\?\") {
        match verbatim.get(..4) {
            Some(prefix) if prefix.eq_ignore_ascii_case(r"UNC\") => (true, &verbatim[4..]),
            _ => (false, verbatim),
        }
    } else if let Some(unc) = path.strip_prefix(r"\\").or_else(|| path.strip_prefix("//")) {
        (true, unc)
    } else {
        (false, path)
    };

    let mut uri = String::from("file://");
    if unc {
        let (host, share) = rest.split_at(rest.find(SEPARATORS)?);
        // The share is a separator and at least one character of a name.
        if !is_unc_host(host) || share.len() < 2 {
            return None;
        }
        if is_this_machine(host) {
            // As an authority, `localhost` means this machine and no UNC
            // host, so a server of that name is written in the path, the
            // form `windows_path` reads back as the UNC path.
            uri.push_str("//");
        }
        encode_into(&mut uri, host, false);
        encode_into(&mut uri, share, true);
    } else {
        let (drive, below) = split_drive(rest)?;
        if !below.starts_with(SEPARATORS) {
            return None;
        }
        uri.push('/');
        uri.push_str(drive);
        encode_into(&mut uri, below, true);
    }
    Some(uri)
}

/// Splits `C:…` into the drive `C:` and what follows it.
fn split_drive(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    (bytes.first()?.is_ascii_alphabetic() && *bytes.get(1)? == b':').then(|| text.split_at(2))
}

/// Appends `text` percent-encoded, keeping `/` as the segment separator.
/// With `backslash_separates`, as in a Windows path, `\` is written as `/`.
fn encode_into(encoded: &mut String, text: &str, backslash_separates: bool) {
    for byte in text.bytes() {
        if byte == b'\\' && backslash_separates {
            encoded.push('/');
        } else if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
}

/// Percent-decodes a URI path into UTF-8 text.
fn decode(encoded: &str) -> Option<String> {
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(&byte) = rest.first() {
        if byte == b'%' {
            let hex = rest.get(1..3)?;
            // from_str_radix alone would admit signs ("%+1"); an escape is
            // exactly two hex digits.
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let hex = std::str::from_utf8(hex).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &rest[3..];
        } else {
            decoded.push(byte);
            rest = &rest[1..];
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The conversions of each operating system are functions of text, so
    // they are tested on every machine. The tests through `to_path` and
    // `from_path` follow, each for the system whose paths it uses.

    #[test]
    fn unix_paths_and_uris_round_trip_percent_encoded() {
        // Arrange
        let plain = "/home/user/project/argument/a.inka";
        let multibyte = "/tmp/議論 project/a.inka";

        // Act & Assert
        assert_eq!(unix_uri(plain), "file:///home/user/project/argument/a.inka");
        assert_eq!(unix_path("", plain).as_deref(), Some(plain));
        assert_eq!(
            unix_uri(multibyte),
            "file:///tmp/%E8%AD%B0%E8%AB%96%20project/a.inka"
        );
        // A backslash is an ordinary character of a Unix file name.
        assert_eq!(unix_uri("/tmp/a\\b.inka"), "file:///tmp/a%5Cb.inka");
    }

    #[test]
    fn unix_refuses_other_machines_and_relative_paths() {
        assert_eq!(
            unix_path("localhost", "/tmp/a.inka").as_deref(),
            Some("/tmp/a.inka")
        );
        assert_eq!(unix_path("LOCALHOST", "/a").as_deref(), Some("/a"));
        assert_eq!(unix_path("host", "/share/a.inka"), None);
        assert_eq!(unix_path("", "tmp/a.inka"), None);
        assert_eq!(unix_path("", ""), None);
    }

    #[test]
    fn windows_drive_paths_become_uris_with_forward_slashes() {
        assert_eq!(
            windows_uri(r"C:\Users\user\project\argument\a.inka").as_deref(),
            Some("file:///C:/Users/user/project/argument/a.inka")
        );
        assert_eq!(
            windows_uri(r"c:\tmp\議論 project\a.inka").as_deref(),
            Some("file:///c:/tmp/%E8%AD%B0%E8%AB%96%20project/a.inka"),
            "the case of the drive letter is kept"
        );
        assert_eq!(
            windows_uri(r"C:\temp\project/argument/a.inka").as_deref(),
            Some("file:///C:/temp/project/argument/a.inka"),
            "both separators of Windows are separators"
        );
        assert_eq!(windows_uri(r"C:\").as_deref(), Some("file:///C:/"));
        assert_eq!(
            windows_uri(r"C:\RUNNER~1\a#b%c.inka").as_deref(),
            Some("file:///C:/RUNNER~1/a%23b%25c.inka")
        );
    }

    #[test]
    fn windows_unc_paths_put_the_host_in_the_authority() {
        assert_eq!(
            windows_uri(r"\\server\share\dir\a.inka").as_deref(),
            Some("file://server/share/dir/a.inka")
        );
        assert_eq!(
            windows_uri(r"\\server\my share\a.inka").as_deref(),
            Some("file://server/my%20share/a.inka")
        );
    }

    #[test]
    fn windows_verbatim_paths_are_named_as_the_plain_path() {
        // What `std::fs::canonicalize` returns on Windows.
        assert_eq!(
            windows_uri(r"\\?\C:\dir\a.inka").as_deref(),
            Some("file:///C:/dir/a.inka")
        );
        assert_eq!(
            windows_uri(r"\\?\UNC\server\share\a.inka").as_deref(),
            Some("file://server/share/a.inka")
        );
    }

    #[test]
    fn windows_refuses_paths_no_file_uri_names() {
        assert_eq!(windows_uri(r"dir\a.inka"), None);
        assert_eq!(windows_uri(r"C:a.inka"), None, "relative to a drive");
        assert_eq!(windows_uri("C:"), None);
        assert_eq!(windows_uri(r"\dir\a.inka"), None, "no drive");
        assert_eq!(windows_uri("/home/user/a.inka"), None);
        assert_eq!(windows_uri(r"\\.\COM1"), None);
        assert_eq!(windows_uri(r"\\.\C:\a.inka"), None);
        assert_eq!(windows_uri(r"\\?\Volume{0000}\a.inka"), None);
        assert_eq!(windows_uri(r"\\server"), None, "no share");
        assert_eq!(windows_uri(r"\\server\"), None, "no share");
    }

    #[test]
    fn windows_drive_uris_become_paths_with_backslashes() {
        assert_eq!(
            windows_path("", "/C:/Users/user/a.inka").as_deref(),
            Some(r"C:\Users\user\a.inka")
        );
        assert_eq!(
            windows_path("localhost", "/c:/tmp/議論 project/a.inka").as_deref(),
            Some(r"c:\tmp\議論 project\a.inka")
        );
        assert_eq!(windows_path("", "/C:/").as_deref(), Some(r"C:\"));
        assert_eq!(windows_path("", "/C:").as_deref(), Some(r"C:\"));
    }

    #[test]
    fn windows_uris_with_a_host_become_unc_paths() {
        assert_eq!(
            windows_path("server", "/share/dir/a.inka").as_deref(),
            Some(r"\\server\share\dir\a.inka")
        );
        assert_eq!(
            windows_path("", "//server/share/a.inka").as_deref(),
            Some(r"\\server\share\a.inka"),
            "the host may be written in the path"
        );
    }

    #[test]
    fn windows_keeps_a_unc_host_named_localhost_apart_from_this_machine() {
        // A server of that name goes into the path, verbatim form included.
        assert_eq!(
            windows_uri(r"\\localhost\share\a.inka").as_deref(),
            Some("file:////localhost/share/a.inka")
        );
        assert_eq!(
            windows_uri(r"\\?\UNC\localhost\share\a.inka").as_deref(),
            Some("file:////localhost/share/a.inka")
        );
        assert_eq!(
            windows_path("", "//localhost/share/a.inka").as_deref(),
            Some(r"\\localhost\share\a.inka")
        );
        // As an authority it still means this machine and its drives.
        assert_eq!(
            windows_path("localhost", "/C:/dir/a.inka").as_deref(),
            Some(r"C:\dir\a.inka")
        );
        assert_eq!(windows_path("localhost", "/share/a.inka"), None);
    }

    #[test]
    fn windows_decodes_a_percent_encoded_host() {
        assert_eq!(
            windows_path("%73erver", "/share/a.inka").as_deref(),
            Some(r"\\server\share\a.inka")
        );
        // Decoded, these select the device namespaces, not a server.
        assert_eq!(windows_path("%2E", "/share/a.inka"), None);
        assert_eq!(windows_path("%3F", "/share/a.inka"), None);
        assert_eq!(windows_path("%zz", "/share/a.inka"), None, "no escape");
    }

    #[test]
    fn windows_refuses_uris_that_name_no_windows_path() {
        assert_eq!(windows_path("", "/home/user/a.inka"), None, "no drive");
        assert_eq!(windows_path("", "/C:a.inka"), None);
        assert_eq!(windows_path("", "C:/a.inka"), None);
        assert_eq!(windows_path("", ""), None);
        assert_eq!(windows_path("server", ""), None, "no share");
        assert_eq!(windows_path("server", "/"), None, "no share");
        assert_eq!(windows_path("server:8080", "/share/a.inka"), None);
        assert_eq!(windows_path("user@server", "/share/a.inka"), None);
        assert_eq!(windows_path("", "//./COM1"), None);
        assert_eq!(windows_path("", "//server"), None);
    }

    #[test]
    fn windows_paths_survive_the_round_trip_as_text() {
        for path in [
            r"C:\Users\user\project\argument\a.inka",
            r"c:\tmp\議論 project\a.inka",
            r"C:\",
            r"\\server\share\dir\a.inka",
            r"\\localhost\share\a.inka",
            r"\\LocalHost\share\a.inka",
        ] {
            // Act
            let uri = Uri::from_str(&windows_uri(path).expect("absolute path converts"))
                .expect("valid uri");
            let authority = uri.authority().map_or("", |authority| authority.as_str());
            let decoded = decode(uri.path().as_str()).expect("valid escapes");

            // Assert
            assert_eq!(windows_path(authority, &decoded).as_deref(), Some(path));
        }
    }

    #[test]
    fn rejects_non_file_schemes_and_relative_paths() {
        // Arrange
        let untitled = Uri::from_str("untitled:Untitled-1").expect("valid uri");
        let rootless = Uri::from_str("file:a.inka").expect("valid uri");

        // Act & Assert
        assert_eq!(to_path(&untitled), None);
        assert_eq!(to_path(&rootless), None);
        assert_eq!(from_path(Path::new("relative/a.inka")), None);
    }

    #[cfg(not(windows))]
    mod on_unix {
        use super::*;

        #[test]
        fn plain_ascii_uri_and_path_round_trip() {
            // Arrange
            let path = Path::new("/home/user/project/argument/a.inka");

            // Act
            let uri = from_path(path).expect("absolute path converts");
            let back = to_path(&uri).expect("file uri resolves");

            // Assert
            assert_eq!(uri.as_str(), "file:///home/user/project/argument/a.inka");
            assert_eq!(back, path);
        }

        #[test]
        fn multibyte_and_space_segments_round_trip_percent_encoded() {
            // Arrange
            let path = Path::new("/tmp/議論 project/a.inka");

            // Act
            let uri = from_path(path).expect("absolute path converts");
            let back = to_path(&uri).expect("file uri resolves");

            // Assert
            assert!(uri.as_str().contains("%20"), "space is encoded: {uri:?}");
            assert_eq!(back, path);
        }

        #[test]
        fn rejects_remote_authorities() {
            // Arrange
            let remote = Uri::from_str("file://host/share/a.inka").expect("valid uri");

            // Act & Assert
            assert_eq!(to_path(&remote), None);
        }

        #[test]
        fn decodes_percent_encoded_documents_sent_by_editors() {
            // Arrange: VS Code sends multibyte path segments percent-encoded.
            let uri = Uri::from_str("file:///tmp/%E8%AD%B0%E8%AB%96/a.inka").expect("valid uri");

            // Act & Assert
            assert_eq!(to_path(&uri), Some(PathBuf::from("/tmp/議論/a.inka")));
        }
    }

    #[cfg(windows)]
    mod on_windows {
        use super::*;

        #[test]
        fn drive_paths_and_uris_round_trip() {
            // Arrange
            let path = Path::new(r"C:\Users\user\議論 project\a.inka");

            // Act
            let uri = from_path(path).expect("absolute path converts");
            let back = to_path(&uri).expect("file uri resolves");

            // Assert
            assert_eq!(
                uri.as_str(),
                "file:///C:/Users/user/%E8%AD%B0%E8%AB%96%20project/a.inka"
            );
            assert_eq!(back, path);
        }

        #[test]
        fn unc_paths_and_uris_round_trip() {
            // Arrange
            let path = Path::new(r"\\server\share\dir\a.inka");

            // Act
            let uri = from_path(path).expect("absolute path converts");
            let back = to_path(&uri).expect("file uri resolves");

            // Assert
            assert_eq!(uri.as_str(), "file://server/share/dir/a.inka");
            assert_eq!(back, path);
        }

        #[test]
        fn decodes_the_drive_colon_as_vs_code_sends_it() {
            // Arrange
            let uri = Uri::from_str("file:///c%3A/Users/user/a.inka").expect("valid uri");

            // Act & Assert
            assert_eq!(to_path(&uri), Some(PathBuf::from(r"c:\Users\user\a.inka")));
        }

        #[test]
        fn a_canonicalized_path_is_named_without_the_verbatim_prefix() {
            // Arrange
            let temp = tempfile::tempdir().expect("temp dir");
            let file = temp.path().join("a.inka");
            std::fs::write(&file, "").expect("write file");
            let canonical = file.canonicalize().expect("the file exists");

            // Act
            let uri = from_path(&canonical).expect("absolute path converts");
            let back = to_path(&uri).expect("file uri resolves");

            // Assert: the path that comes back names the same file.
            assert!(!uri.as_str().contains('?'), "got {uri:?}");
            assert_eq!(back.canonicalize().expect("the file exists"), canonical);
        }

        #[test]
        fn rejects_paths_without_a_drive() {
            // Arrange
            let unix = Uri::from_str("file:///home/user/a.inka").expect("valid uri");

            // Act & Assert
            assert_eq!(to_path(&unix), None);
            assert_eq!(from_path(Path::new(r"\dir\a.inka")), None);
        }
    }
}
